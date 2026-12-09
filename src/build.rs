//! Project assembly: Gerbers → pcb2gcode → SVG masks → `.ryp` ZIP.
//!
//! This program is free software; you can redistribute it and/or modify
//! it under the terms of the GNU General Public License as published by
//! the Free Software Foundation; either version 2 of the License, or
//! (at your option) any later version.
//!
//! This program is distributed in the hope that it will be useful,
//! but WITHOUT ANY WARRANTY; without even the implied warranty of
//! MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
//! GNU General Public License for more details.

use crate::drill::{load_drill_holes, DrillHole};
use crate::gerber::{board_from_gerber, find_edge_cuts, find_gerber, Board};
use crate::pcb2gcode::{find_binary, first_gcode_point, run as run_pcb2gcode};
use crate::project::{
    contour_step, document, engrave_step, geometry_value, layer, source_asset, stock_asset,
    stock_item, workpiece, UidGenerator,
};
use crate::svg::{inverted_svg, recolor_svg, SvgDocument};
use crate::{LayerKind, Matrix3, Result, DOTS_PER_MM};
use serde_json::Value;
use std::env;
use std::fs;
use std::io;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process;
use std::sync::atomic::{AtomicU64, Ordering};

/// Options shared by the CLI and library callers.
#[derive(Clone, Debug)]
pub struct BuildOptions {
    /// Explicit path to pcb2gcode. When absent it is discovered automatically.
    pub pcb2gcode: Option<PathBuf>,
    /// Raster line spacing in millimetres.
    pub line_interval_mm: f64,
    /// Raster sample spacing in millimetres.
    pub sample_interval_mm: f64,
    /// Raster resolution used by Rayforge.
    pub pixels_per_mm: i64,
    /// Write the embedded SVG files next to the output project.
    pub write_svg_previews: bool,
    /// Seed used for deterministic UIDs; the CLI uses a time-based value.
    pub uid_seed: u64,
}

impl Default for BuildOptions {
    fn default() -> Self {
        Self {
            pcb2gcode: None,
            line_interval_mm: 0.025,
            sample_interval_mm: 0.01,
            pixels_per_mm: 200,
            write_svg_previews: true,
            uid_seed: 0,
        }
    }
}

/// Already generated inputs for one layer.
#[derive(Clone, Debug)]
pub struct LayerInput {
    /// Layer kind, controlling inversion and workflow step type.
    pub kind: LayerKind,
    /// Parsed pcb2gcode SVG.
    pub document: SvgDocument,
    /// Matching NGC text, used for back-side alignment.
    pub ngc_text: String,
    /// Where the embedded SVG preview should be written.
    pub preview_path: Option<PathBuf>,
}

impl LayerInput {
    /// Parse raw pcb2gcode output into a layer input.
    ///
    /// # Errors
    ///
    /// Returns an error when the SVG cannot be parsed.
    pub fn parse(
        kind: LayerKind,
        svg_text: &str,
        ngc_text: &str,
        preview_path: Option<PathBuf>,
    ) -> Result<Self> {
        Ok(Self {
            kind,
            document: SvgDocument::parse(svg_text)?,
            ngc_text: ngc_text.to_string(),
            preview_path,
        })
    }
}

/// One line of the build report.
#[derive(Clone, Copy, Debug)]
pub struct LayerSummary {
    /// Layer that was built.
    pub kind: LayerKind,
    /// Number of M/L commands written to `pristine_geometry`.
    pub geometry_commands: usize,
    /// Number of workflow steps created for the layer.
    pub steps: usize,
}

/// Result of a successful build.
#[derive(Clone, Debug)]
pub struct BuildSummary {
    /// Detected board bounds.
    pub board: Board,
    /// Layers included in the project.
    pub layers: Vec<LayerSummary>,
}

fn validate(options: &BuildOptions) -> Result<()> {
    if options.line_interval_mm <= 0.0
        || options.sample_interval_mm <= 0.0
        || options.pixels_per_mm <= 0
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "line interval, sample interval and pixels per mm must be positive",
        )
        .into());
    }
    Ok(())
}

/// Compute the normalization matrix stored in `source_segment`.
///
/// Front and outline map SVG dots directly to board space. Back uses the
/// first SVG point and the first G-code move to recover the X mirror applied
/// by pcb2gcode.
///
/// # Errors
///
/// Returns an error when the SVG or NGC contains no usable first point.
pub fn normalization_matrix(
    kind: LayerKind,
    document: &SvgDocument,
    ngc_text: &str,
    board: Board,
) -> Result<Matrix3> {
    let a = 1.0 / (DOTS_PER_MM * board.width_mm);
    let e = -1.0 / (DOTS_PER_MM * board.height_mm);

    if kind != LayerKind::Back {
        return Ok([[a, 0.0, 0.0], [0.0, e, 1.0], [0.0, 0.0, 1.0]]);
    }

    let (svg_x, svg_y) = document.first_point()?;
    let (gcode_x, gcode_y) = first_gcode_point(ngc_text)?;
    let dx = -gcode_x - svg_x / DOTS_PER_MM;
    let dy = gcode_y + svg_y / DOTS_PER_MM;
    let c = (dx - board.x_min_mm) / board.width_mm;
    let f = (dy - board.y_min_mm) / board.height_mm;

    Ok([[a, 0.0, c], [0.0, e, f], [0.0, 0.0, 1.0]])
}

fn board_viewbox(board: Board) -> (f64, f64) {
    (board.width_mm * DOTS_PER_MM, board.height_mm * DOTS_PER_MM)
}

fn preview_path(output: &Path, kind: LayerKind) -> PathBuf {
    let parent = output
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let stem = output
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or("project");
    parent.join(format!("{stem}_{}.svg", kind.key()))
}

/// Assemble a `.ryp` project from already generated layer inputs.
///
/// This is the testable core of the converter; it never invokes pcb2gcode.
///
/// # Errors
///
/// Returns an error on invalid options, malformed geometry or ZIP I/O failure.
pub fn build_project_from_inputs(
    board: Board,
    inputs: Vec<LayerInput>,
    output: &Path,
    options: &BuildOptions,
    holes: Vec<DrillHole>,
) -> Result<BuildSummary> {
    validate(options)?;
    let parent = output
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;

    let mut ids = UidGenerator::new(options.uid_seed);
    let stock_json = stock_asset(&mut ids, board);
    let stock_uid = stock_json["uid"]
        .as_str()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "stock asset has no uid"))?
        .to_string();
    let mut assets = vec![stock_json];

    let mut layers = Vec::new();
    let mut summary = Vec::new();

    for input in inputs {
        let norm = normalization_matrix(input.kind, &input.document, &input.ngc_text, board)?;
        let viewbox = if input.kind.is_copper() {
            board_viewbox(board)
        } else {
            input.document.viewbox
        };
        let svg = if input.kind.is_copper() {
            inverted_svg(&input.document, input.kind, norm, board, &holes).into_bytes()
        } else {
            // pcb2gcode colours paths per net; normalize the outline to black.
            recolor_svg(&input.document.original, "#000000", "#000000").into_bytes()
        };
        let destination = input
            .preview_path
            .unwrap_or_else(|| preview_path(output, input.kind));
        if options.write_svg_previews {
            if let Some(parent) = destination.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(&destination, &svg)?;
        }

        let commands = input.document.commands();
        let geometry_commands = commands
            .iter()
            .filter(|command| !matches!(command, crate::svg::PathCommand::Close))
            .count();
        let asset = source_asset(&mut ids, input.kind.label(), &destination, &svg, viewbox);
        let asset_uid = asset["uid"]
            .as_str()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "source asset has no uid"))?
            .to_string();
        let workpiece_json = workpiece(
            &mut ids,
            input.kind.label(),
            &asset_uid,
            geometry_value(&commands),
            norm,
            board,
            viewbox,
        );
        let steps = if input.kind.is_copper() {
            let name = format!("{} - paint removal mask", input.kind.label());
            let scan_angle = if input.kind == LayerKind::Back {
                90.0
            } else {
                0.0
            };
            vec![engrave_step(&mut ids, &name, options, scan_angle)]
        } else {
            vec![contour_step(
                &mut ids,
                "Cut board outline",
                options.pixels_per_mm,
            )]
        };
        let step_count = steps.len();
        layers.push(layer(&mut ids, input.kind, workpiece_json, steps));
        assets.push(asset);
        summary.push(LayerSummary {
            kind: input.kind,
            geometry_commands,
            steps: step_count,
        });
    }

    let stock = stock_item(&mut ids, board, &stock_uid);
    let doc = document(&mut ids, layers, stock, assets);
    write_project(output, &doc)?;

    Ok(BuildSummary {
        board,
        layers: summary,
    })
}

fn write_project(output: &Path, doc: &Value) -> Result<()> {
    let file = fs::File::create(output)?;
    let mut writer = zip::ZipWriter::new(file);
    let options: zip::write::FileOptions<'_, '_, ()> =
        zip::write::FileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    writer.start_file("project.json", options)?;
    writer.write_all(serde_json::to_string_pretty(doc)?.as_bytes())?;
    writer.finish()?;
    Ok(())
}

struct TempDir(PathBuf);

impl TempDir {
    fn new(prefix: &str) -> Result<Self> {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let counter = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = env::temp_dir().join(format!("{prefix}-{}-{counter}", process::id()));
        fs::create_dir_all(&path)?;
        Ok(Self(path))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn gerber_suffix(kind: LayerKind) -> &'static str {
    match kind {
        LayerKind::Front => "F_Cu",
        LayerKind::Back => "B_Cu",
        LayerKind::Outline => "Edge_Cuts",
    }
}

/// Run pcb2gcode on a Gerber directory and assemble the Rayforge project.
///
/// # Errors
///
/// Returns an error when pcb2gcode is missing, fails, or produces unusable
/// output.
pub fn build_project(
    gerber_dir: &Path,
    output: &Path,
    options: &BuildOptions,
) -> Result<BuildSummary> {
    validate(options)?;
    let board = board_from_gerber(&find_edge_cuts(gerber_dir)?)?;
    // Load drill holes; missing file is a warning, not an error.
    let holes: Vec<DrillHole> = match load_drill_holes(gerber_dir) {
        Ok(Some(h)) => h,
        Ok(None) => Vec::new(),
        Err(e) => {
            eprintln!("warning: could not load drill file: {e}");
            Vec::new()
        }
    };
    let binary = find_binary(options.pcb2gcode.as_deref())?;
    let temp = TempDir::new("gerber2ryp")?;

    let mut inputs = Vec::new();
    for kind in [LayerKind::Front, LayerKind::Back, LayerKind::Outline] {
        let Ok(gerber) = find_gerber(gerber_dir, gerber_suffix(kind)) else {
            eprintln!("warning: no {} Gerber; skipping", kind.label());
            continue;
        };
        let workdir = temp.path().join(kind.key());
        let generated = run_pcb2gcode(&binary, &gerber, kind, &workdir)?;
        inputs.push(LayerInput::parse(
            kind,
            &generated.svg_text,
            &generated.ngc_text,
            Some(preview_path(output, kind)),
        )?);
    }

    if inputs.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("no supported Gerbers in {}", gerber_dir.display()),
        )
        .into());
    }

    build_project_from_inputs(board, inputs, output, options, holes)
}
