//! Rayforge `project.json` construction.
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

use crate::gerber::Board;
use crate::svg::PathCommand;
use crate::{LayerKind, Matrix3};
use base64::Engine;
use serde_json::{json, Value};
use std::path::Path;

/// Deterministic UUID-like id generator.
#[derive(Debug)]
pub struct UidGenerator {
    seed: u64,
    counter: u64,
}

impl UidGenerator {
    /// Create a generator with a fixed seed.
    #[must_use]
    pub const fn new(seed: u64) -> Self {
        Self { seed, counter: 0 }
    }

    /// Return the next unique id.
    #[must_use]
    pub fn new_id(&mut self) -> String {
        self.counter = self.counter.wrapping_add(1);
        let first = mix64(self.seed ^ self.counter);
        let second = mix64(first ^ self.counter.rotate_left(17));
        format!(
            "{:08x}-{:04x}-4{:03x}-a{:03x}-{:012x}",
            first >> 32,
            (first >> 16) & 0xffff,
            first & 0x0fff,
            (second >> 16) & 0x0fff,
            second & 0xffff_ffff_ffff
        )
    }
}

fn mix64(mut value: u64) -> u64 {
    value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    value ^ (value >> 31)
}

fn identity() -> Value {
    json!([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]])
}

/// Serialize parsed SVG commands as a Rayforge `Geometry` object.
#[must_use]
pub fn geometry_value(commands: &[PathCommand]) -> Value {
    let encoded: Vec<Value> = commands
        .iter()
        .filter_map(|command| match *command {
            PathCommand::Move(x, y) | PathCommand::Line(x, y) => {
                let name = if matches!(*command, PathCommand::Move(..)) {
                    "M"
                } else {
                    "L"
                };
                Some(json!([name, x, y, 0.0]))
            }
            PathCommand::Close => None,
        })
        .collect();
    let last_move_to = commands
        .iter()
        .rev()
        .find_map(|command| match *command {
            PathCommand::Move(x, y) => Some(vec![x, y, 0.0]),
            PathCommand::Line(..) | PathCommand::Close => None,
        })
        .unwrap_or_else(|| vec![0.0, 0.0, 0.0]);

    json!({
        "last_move_to": last_move_to,
        "uniform_scalable": true,
        "commands": encoded,
    })
}

/// Create the stock asset.
#[must_use]
pub fn stock_asset(uids: &mut UidGenerator, board: Board) -> Value {
    let geometry = geometry_value(&[
        PathCommand::Move(0.0, 0.0),
        PathCommand::Line(board.width_mm, 0.0),
        PathCommand::Line(board.width_mm, board.height_mm),
        PathCommand::Line(0.0, board.height_mm),
        PathCommand::Line(0.0, 0.0),
    ]);
    json!({
        "uid": uids.new_id(),
        "type": "stock",
        "name": "PCB blank",
        "geometry": geometry,
        "thickness": 3.0,
        "material_uid": null,
        "hidden": false,
    })
}

/// Create the stock item child.
#[must_use]
pub fn stock_item(uids: &mut UidGenerator, board: Board, stock_uid: &str) -> Value {
    json!({
        "uid": uids.new_id(),
        "type": "stockitem",
        "name": "PCB blank",
        "matrix": [
            [board.width_mm, 0.0, 0.0],
            [0.0, board.height_mm, 0.0],
            [0.0, 0.0, 1.0],
        ],
        "stock_asset_uid": stock_uid,
        "visible": true,
    })
}

/// Create a source asset containing the generated SVG.
#[must_use]
pub fn source_asset(
    uids: &mut UidGenerator,
    name: &str,
    source_file: &Path,
    svg: &[u8],
    viewbox: (f64, f64),
) -> Value {
    let width_mm = viewbox.0 / crate::DOTS_PER_MM;
    let height_mm = viewbox.1 / crate::DOTS_PER_MM;
    json!({
        "uid": uids.new_id(),
        "type": "source",
        "name": name,
        "source_file": source_file.to_string_lossy(),
        "renderer_name": "SvgRenderer",
        "original_data": base64::engine::general_purpose::STANDARD.encode(svg),
        "base_render_data": null,
        "thumbnail_data": null,
        "metadata": {
            "viewbox": [0.0, 0.0, viewbox.0, viewbox.1],
            "untrimmed_width_mm": width_mm,
            "untrimmed_height_mm": height_mm,
        },
        "width_px": viewbox.0.round() as i64,
        "height_px": viewbox.1.round() as i64,
        "width_mm": width_mm,
        "height_mm": height_mm,
        "hidden": false,
        "auto_reload": false,
    })
}

/// Create a workpiece with normalized geometry.
#[must_use]
pub fn workpiece(
    uids: &mut UidGenerator,
    name: &str,
    asset_uid: &str,
    geometry: Value,
    normalization: Matrix3,
    board: Board,
    viewbox: (f64, f64),
) -> Value {
    json!({
        "uid": uids.new_id(),
        "type": "workpiece",
        "name": name,
        "matrix": [
            [board.width_mm, 0.0, 0.0],
            [0.0, board.height_mm, 0.0],
            [0.0, 0.0, 1.0],
        ],
        "width_mm": board.width_mm,
        "height_mm": board.height_mm,
        "anchor_mode": "CORNER",
        "tabs": [],
        "tabs_enabled": true,
        "source_segment": {
            "source_asset_uid": asset_uid,
            "image_modifier_chain": [],
            "vectorization_spec": {
                "type": "PassthroughSpec",
                "active_layer_ids": null,
                "layer_import_mode": "flatten",
                "layer_source": "svg_layers",
                "color_attr": "any",
                "trim_padding": 0.01,
                "flatten_z": true,
                "ppi": 96.0,
            },
            "crop_window_px": [0.0, 0.0, viewbox.0, viewbox.1],
            "cropped_width_mm": board.width_mm,
            "cropped_height_mm": board.height_mm,
            "layer_id": null,
            "pristine_geometry": geometry,
            "normalization_matrix": normalization,
        },
        "edited_boundaries": null,
        "image_edits": [],
        "geometry_provider_uid": null,
        "geometry_provider_params": {},
        "source_asset_uid": asset_uid,
    })
}

fn base_step(
    uids: &mut UidGenerator,
    step_type: &str,
    typelabel: &str,
    name: &str,
    speed: i64,
    power: f64,
    pixels_per_mm: i64,
) -> Value {
    json!({
        "uid": uids.new_id(),
        "type": "step",
        "step_type": step_type,
        "name": name,
        "matrix": identity(),
        "typelabel": typelabel,
        "visible": true,
        "selected_head_uid": null,
        "workpiece_uids": [],
        "generated_workpiece_uid": null,
        "applied_recipe_uid": null,
        "per_workpiece_transformers_dicts": [
            {"name": "Optimize", "enabled": true},
        ],
        "per_step_transformers_dicts": [
            {"name": "MergeLinesTransformer", "enabled": true,
             "tolerance": 0.01},
            {"name": "Optimize", "enabled": true},
        ],
        "pixels_per_mm": [pixels_per_mm, pixels_per_mm],
        "cut_speed": speed,
        "max_cut_speed": 10000,
        "travel_speed": 5000,
        "max_travel_speed": 10000,
        "coolant_method": "OFF",
        "children": [],
        "power": power,
        "max_power": 1000,
        "power_mode": "DYNAMIC",
        "air_assist": false,
        "tab_power": 0.0,
        "frequency": 0,
        "pulse_width": 0,
    })
}

/// Create the raster paint-removal step used on copper layers.
#[must_use]
pub fn engrave_step(
    uids: &mut UidGenerator,
    name: &str,
    options: &crate::build::BuildOptions,
    scan_angle: f64,
) -> Value {
    let mut step = base_step(
        uids,
        "EngraveStep",
        "Engrave",
        name,
        3000,
        0.5,
        options.pixels_per_mm,
    );
    let extra = json!({
        "scan_angle": scan_angle,
        "depth_mode": "POWER_MODULATION",
        "auto_levels": true,
        "black_point": 0,
        "white_point": 255,
        "threshold": 128,
        "line_interval_mm": options.line_interval_mm,
        "sample_interval_mm": options.sample_interval_mm,
        "dot_width_correction_mm": 0.0,
        "min_power_level": 0.0,
        "max_power_level": 1000,
        "num_power_levels": 25,
        "offset_x_mm": 0.0,
        "offset_y_mm": 0.0,
        "scan_mode": "SEGMENTED",
        "cross_hatch": false,
        "num_depth_levels": 5,
        "z_step_down": 0.0,
        "angle_increment": 0.0,
        "dither_algorithm": null,
        "dither_serpentine": true,
        "dither_min_feature_px": null,
        "dither_linear": false,
        "halftone_cell_mm": 0.5,
        "halftone_angle": 45.0,
        "bidir_x_offset_mm": 0.0,
    });
    merge(&mut step, extra);
    step
}

/// Create the board outline contour step.
#[must_use]
pub fn contour_step(uids: &mut UidGenerator, name: &str, pixels_per_mm: i64) -> Value {
    let mut step = base_step(
        uids,
        "ContourStep",
        "Contour",
        name,
        8000,
        1.0,
        pixels_per_mm,
    );
    merge(
        &mut step,
        json!({
            "cut_side": "CENTERLINE",
            "cut_order": "INSIDE_OUTSIDE",
            "remove_inner_paths": false,
            "offset_mm": 0.0,
            "overcut": 1.0,
            "override_threshold": false,
            "threshold": 0.5,
        }),
    );
    step
}

fn merge(target: &mut Value, extra: Value) {
    let Some(target) = target.as_object_mut() else {
        return;
    };
    let Some(extra) = extra.as_object() else {
        return;
    };
    for (key, value) in extra {
        target.insert(key.clone(), value.clone());
    }
}

/// Create a layer containing a workpiece and a workflow.
#[must_use]
pub fn layer(
    uids: &mut UidGenerator,
    kind: LayerKind,
    workpiece: Value,
    steps: Vec<Value>,
) -> Value {
    json!({
        "uid": uids.new_id(),
        "type": "layer",
        "name": kind.label(),
        "matrix": identity(),
        "visible": true,
        "rotary_enabled": false,
        "rotary_diameter": 25.0,
        "rotary_module_uid": null,
        "stock_material_uid": null,
        "color": kind.color(),
        "wcs": null,
        "children": [
            workpiece,
            {
                "uid": uids.new_id(),
                "type": "workflow",
                "name": format!("{} Workflow", kind.label()),
                "matrix": identity(),
                "children": steps,
            },
        ],
    })
}

/// Create the top-level document.
#[must_use]
pub fn document(
    uids: &mut UidGenerator,
    layers: Vec<Value>,
    stock_item: Value,
    assets: Vec<Value>,
) -> Value {
    let mut children = layers;
    children.push(stock_item);
    json!({
        "uid": uids.new_id(),
        "type": "doc",
        "active_layer_index": 0,
        "children": children,
        "assets": assets,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_unique_ids() {
        let mut ids = UidGenerator::new(7);
        let first = ids.new_id();
        let second = ids.new_id();
        assert_ne!(first, second);
        assert_eq!(first.len(), 36);
    }

    #[test]
    fn geometry_skips_close_commands() {
        let geometry = geometry_value(&[
            PathCommand::Move(1.0, 2.0),
            PathCommand::Line(3.0, 4.0),
            PathCommand::Close,
        ]);
        assert_eq!(geometry["commands"].as_array().unwrap().len(), 2);
        assert_eq!(geometry["last_move_to"][0], 1.0);
    }
}
