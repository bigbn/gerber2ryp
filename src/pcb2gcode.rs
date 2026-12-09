//! pcb2gcode invocation and output discovery.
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

use crate::{LayerKind, Result};
use std::env;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Generated SVG and NGC text for one layer.
#[derive(Clone, Debug)]
pub struct GeneratedLayer {
    /// Filled Gerber polygons from `outp0_original_<layer>.svg`.
    pub svg_text: String,
    /// Matching machine code, needed for back-side alignment.
    pub ngc_text: String,
}

fn is_executable(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(path).is_ok_and(|meta| meta.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn path_from_env(name: &str) -> Option<PathBuf> {
    env::var_os(name).map(PathBuf::from)
}

/// Locate pcb2gcode.
///
/// # Errors
///
/// Returns an error when no usable binary can be found.
pub fn find_binary(explicit: Option<&Path>) -> Result<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(path) = explicit {
        candidates.push(path.to_path_buf());
    }
    if let Some(path) = path_from_env("PCB2GCODE") {
        candidates.push(path);
    }
    if let Some(path) = path_from_env("PATH") {
        for dir in env::split_paths(&path) {
            candidates.push(dir.join("pcb2gcode"));
        }
    }
    if let Ok(exe) = env::current_exe() {
        if let Some(parent) = exe.parent() {
            candidates.push(parent.join("pcb2gcode"));
            if let Some(parent) = parent.parent() {
                candidates.push(parent.join("pcb2gcode-3.1.0/build/pcb2gcode"));
            }
        }
    }
    candidates.push(PathBuf::from(
        "/media/DATA500GB/Projects/pcb2gcode-3.1.0/build/pcb2gcode",
    ));

    candidates
        .into_iter()
        .find(|path| is_executable(path))
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "pcb2gcode not found; set PCB2GCODE=/path/to/pcb2gcode",
            )
            .into()
        })
}

fn svg_candidates(dir: &Path, layer: LayerKind) -> Vec<PathBuf> {
    let key = layer.key();
    [
        format!("outp0_original_{key}.svg"),
        format!("traced_{key}_final.svg"),
        format!("traced_{key}.svg"),
        format!("processed_{key}_final.svg"),
        format!("processed_{key}.svg"),
    ]
    .iter()
    .map(|name| dir.join(name))
    .collect()
}

/// Run pcb2gcode for a single Gerber layer.
///
/// # Errors
///
/// Returns an error on a non-zero pcb2gcode exit or missing output files.
pub fn run(
    binary: &Path,
    gerber: &Path,
    layer: LayerKind,
    output_dir: &Path,
) -> Result<GeneratedLayer> {
    fs::create_dir_all(output_dir)?;

    let mut command = Command::new(binary);
    command
        .arg(format!("--{}", layer.key()))
        .arg(gerber)
        .args([
            "--metric",
            "--metricoutput",
            "--zwork",
            "-0.3",
            "--zsafe",
            "5",
            "--zchange",
            "10",
            "--zchange-absolute",
            "--mill-feed",
            "12000",
            "--mill-speed",
            "1000",
            "--output-dir",
        ])
        .arg(output_dir);

    if layer == LayerKind::Outline {
        command.args([
            "--zcut",
            "-3",
            "--cut-feed",
            "12000",
            "--cut-speed",
            "1000",
            "--cut-infeed",
            "0.3",
            "--cutter-diameter",
            "0.01",
        ]);
    }

    let output = command.output()?;
    if !output.status.success() {
        let tail = String::from_utf8_lossy(&output.stdout);
        let tail = tailchars(&tail, 4000);
        return Err(
            io::Error::other(format!("pcb2gcode failed for {}: {tail}", layer.key())).into(),
        );
    }

    let svg_path = svg_candidates(output_dir, layer)
        .into_iter()
        .find(|path| path.is_file())
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                format!("pcb2gcode produced no SVG for {}", layer.key()),
            )
        })?;
    let ngc_path = output_dir.join(format!("{}.ngc", layer.key()));

    Ok(GeneratedLayer {
        svg_text: fs::read_to_string(svg_path)?,
        ngc_text: fs::read_to_string(ngc_path)?,
    })
}

fn tailchars(text: &str, limit: usize) -> &str {
    let start = text.len().saturating_sub(limit);
    text.get(start..).unwrap_or(text)
}

/// First `G00`/`G01` line containing an X/Y move in an NGC file.
///
/// Lines such as `G00 S1000` or `G53 G00 Z10` are ignored; the first line
/// with both axes is used.
///
/// # Errors
///
/// Returns an error when no suitable move exists.
pub fn first_gcode_point(text: &str) -> Result<(f64, f64)> {
    for line in text.lines() {
        let code = line.split('(').next().unwrap_or(line);
        if has_move(code) {
            if let Some(point) = axes(code) {
                return Ok(point);
            }
        }
    }
    Err(io::Error::new(
        io::ErrorKind::InvalidData,
        "no G00/G01 X..Y.. move in generated .ngc",
    )
    .into())
}

fn has_move(code: &str) -> bool {
    let bytes = code.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'G' {
            let start = index + 1;
            let mut end = start;
            while end < bytes.len() && bytes[end].is_ascii_digit() {
                end += 1;
            }
            if end > start {
                if let Ok(value) = code[start..end].parse::<i32>() {
                    if matches!(value, 0 | 1) {
                        return true;
                    }
                }
            }
            index = end;
        } else {
            index += 1;
        }
    }
    false
}

fn axes(code: &str) -> Option<(f64, f64)> {
    let bytes = code.as_bytes();
    let x = find_axis(code, bytes, b'X')?;
    let y = find_axis(code, bytes, b'Y')?;
    Some((x, y))
}

fn find_axis(code: &str, bytes: &[u8], axis: u8) -> Option<f64> {
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == axis {
            let start = index + 1;
            let mut end = start;
            if matches!(bytes.get(end), Some(b'-' | b'+')) {
                end += 1;
            }
            while end < bytes.len() && (bytes[end].is_ascii_digit() || bytes[end] == b'.') {
                end += 1;
            }
            if end > start {
                if let Ok(value) = code[start..end].parse::<f64>() {
                    return Some(value);
                }
            }
        }
        index += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_first_gcode_move() {
        let ngc = "G21\nG00 X-91.11000 Y-105.00505\nG01 Z-0.3\n";
        assert_eq!(first_gcode_point(ngc).unwrap(), (-91.11, -105.00505));
    }

    #[test]
    fn skips_gcode_lines_without_axes() {
        let ngc = "G00 S1000\nG53 G00 Z10.00000 (retract)\nG00X1.5Y-2.25\n";
        assert_eq!(first_gcode_point(ngc).unwrap(), (1.5, -2.25));
    }

    #[test]
    fn rejects_missing_move() {
        assert!(first_gcode_point("G21\nM30\n").is_err());
    }
}
