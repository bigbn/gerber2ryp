//! End-to-end tests for the `.ryp` writer.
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

use base64::Engine;
use gerber2ryp::drill::DrillHole;
use gerber2ryp::gerber::board_from_gerber;
use gerber2ryp::svg::SvgDocument;
use gerber2ryp::{
    build_project_from_inputs, normalization_matrix, Board, BuildOptions, LayerInput, LayerKind,
    DOTS_PER_MM,
};
use serde_json::Value;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use zip::ZipArchive;

const FRONT_SVG: &str = include_str!("fixtures/front.svg");
const BACK_SVG: &str = include_str!("fixtures/back.svg");
const OUTLINE_SVG: &str = include_str!("fixtures/outline.svg");
const BACK_NGC: &str = include_str!("fixtures/back.ngc");

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join(name)
}

fn board() -> Board {
    board_from_gerber(&fixture("edge_cuts.gbr")).unwrap()
}

fn build(output: &Path) -> Value {
    let options = BuildOptions {
        uid_seed: 42,
        write_svg_previews: false,
        ..BuildOptions::default()
    };
    let inputs = vec![
        LayerInput::parse(LayerKind::Front, FRONT_SVG, "", None).unwrap(),
        LayerInput::parse(LayerKind::Back, BACK_SVG, BACK_NGC, None).unwrap(),
        LayerInput::parse(LayerKind::Outline, OUTLINE_SVG, "", None).unwrap(),
    ];
    build_project_from_inputs(board(), inputs, output, &options, Vec::<DrillHole>::new()).unwrap();

    let file = File::open(output).unwrap();
    let mut archive = ZipArchive::new(file).unwrap();
    let mut json = String::new();
    archive
        .by_name("project.json")
        .unwrap()
        .read_to_string(&mut json)
        .unwrap();
    serde_json::from_str(&json).unwrap()
}

fn steps(layer: &Value) -> &Vec<Value> {
    layer["children"][1]["children"].as_array().unwrap()
}

fn decoded_asset(doc: &Value, index: usize) -> String {
    let encoded = doc["assets"][index]["original_data"].as_str().unwrap();
    String::from_utf8(
        base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .unwrap(),
    )
    .unwrap()
}

#[test]
fn builds_paint_etch_project_structure() {
    let dir = tempfile::tempdir().unwrap();
    let doc = build(&dir.path().join("board.ryp"));

    assert_eq!(doc["type"], "doc");
    assert_eq!(doc["active_layer_index"], 0);
    assert_eq!(doc["assets"].as_array().unwrap().len(), 4);

    let children = doc["children"].as_array().unwrap();
    assert_eq!(children.len(), 4);
    assert_eq!(children[0]["name"], "Front Copper");
    assert_eq!(children[1]["name"], "Back Copper");
    assert_eq!(children[2]["name"], "Board Outline");
    assert_eq!(children[3]["type"], "stockitem");

    for layer in children.iter().take(3) {
        let segments = layer["children"][0]["source_segment"]["pristine_geometry"]["commands"]
            .as_array()
            .unwrap();
        assert!(!segments.is_empty());
        assert!(segments
            .iter()
            .all(|command| { matches!(command[0].as_str().unwrap(), "M" | "L") }));
    }

    let front_steps = steps(&children[0]);
    assert_eq!(front_steps.len(), 1);
    assert_eq!(front_steps[0]["step_type"], "EngraveStep");
    assert_eq!(front_steps[0]["name"], "Front Copper - paint removal mask");
    assert_eq!(front_steps[0]["line_interval_mm"], 0.025);
    assert_eq!(front_steps[0]["sample_interval_mm"], 0.01);
    assert_eq!(front_steps[0]["pixels_per_mm"][0], 200);

    let back_steps = steps(&children[1]);
    assert_eq!(back_steps.len(), 1);
    assert_eq!(back_steps[0]["step_type"], "EngraveStep");
    assert_eq!(back_steps[0]["scan_angle"], 90.0);

    let outline_steps = steps(&children[2]);
    assert_eq!(outline_steps.len(), 1);
    assert_eq!(outline_steps[0]["step_type"], "ContourStep");
    assert_eq!(outline_steps[0]["name"], "Cut board outline");
}

#[test]
fn writes_inverted_masks_and_preserves_holes() {
    let dir = tempfile::tempdir().unwrap();
    let doc = build(&dir.path().join("board.ryp"));

    let front = decoded_asset(&doc, 1);
    assert!(front.contains("fill=\"#000000\""));
    assert!(front.contains("fill:#ffffff"));
    assert!(front.contains("fill-rule=\"evenodd\""));
    assert!(!front.contains("rgb(33,1,197)"));

    let back = decoded_asset(&doc, 2);
    assert!(back.contains("fill=\"#000000\""));
    let norm = &doc["children"][1]["children"][0]["source_segment"]["normalization_matrix"];
    let tx = norm[0][2].as_f64().unwrap() * board().width_mm * DOTS_PER_MM;
    let ty = (1.0 - norm[1][2].as_f64().unwrap()) * board().height_mm * DOTS_PER_MM;
    let start = back.find("matrix(1 0 0 1 ").unwrap() + "matrix(1 0 0 1 ".len();
    let values = &back[start..back[start..].find(')').unwrap() + start];
    let parsed: Vec<f64> = values
        .split_whitespace()
        .map(|value| value.parse::<f64>().unwrap())
        .collect();
    assert!((parsed[0] - tx).abs() < 1e-6);
    assert!((parsed[1] - ty).abs() < 1e-6);

    let outline = decoded_asset(&doc, 3);
    assert!(outline.contains("fill=\"#000000\""));
    assert!(outline.contains("stroke=\"#000000\""));
    assert!(!outline.contains("rgb(33,1,197)"));
}

#[test]
fn computes_back_normalization_from_gcode() {
    let board = board();
    let front = SvgDocument::parse(FRONT_SVG).unwrap();
    let front_norm = normalization_matrix(LayerKind::Front, &front, "", board).unwrap();
    assert_eq!(front_norm[0][2], 0.0);
    assert_eq!(front_norm[1][2], 1.0);

    let back = SvgDocument::parse(BACK_SVG).unwrap();
    let norm = normalization_matrix(LayerKind::Back, &back, BACK_NGC, board).unwrap();
    let (sx, sy) = back.first_point().unwrap();
    let expected_c = (-(-91.11) - sx / DOTS_PER_MM - board.x_min_mm) / board.width_mm;
    let expected_f = (-105.00505 + sy / DOTS_PER_MM - board.y_min_mm) / board.height_mm;
    assert!((norm[0][2] - expected_c).abs() < 1e-9);
    assert!((norm[1][2] - expected_f).abs() < 1e-9);
}
