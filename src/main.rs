//! Command-line entry point for `gerber2ryp`.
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

use gerber2ryp::{build_project, BuildOptions, Result};
use std::env;
use std::path::PathBuf;
use std::process;
use std::time::{SystemTime, UNIX_EPOCH};

const HELP: &str = "\
gerber2ryp — convert KiCad Gerbers into a Rayforge .ryp project

USAGE:
    gerber2ryp <GERBER_DIR> <OUTPUT.ryp> [OPTIONS]

OPTIONS:
        --pcb2gcode <PATH>       Path to pcb2gcode (also: PCB2GCODE env var)
        --line-interval <MM>     Raster line spacing (default: 0.025)
        --sample-interval <MM>   Raster sample spacing (default: 0.01)
        --no-svg-previews        Do not write SVG copies next to the project
    -h, --help                   Print this help
    -V, --version                Print the version

WORKFLOW:
    Front copper: black raster = laser on (paint removal), white = keep paint.
    Back copper:  same inversion, aligned with pcb2gcode's X mirror.
    Outline:      one vector ContourStep, no raster engraving.
";

fn main() {
    if let Err(error) = run() {
        eprintln!("error: {error}");
        process::exit(1);
    }
}

fn run() -> Result<()> {
    let args: Vec<String> = env::args().skip(1).collect();
    let mut options = BuildOptions::default();
    let mut positional = Vec::new();
    let mut index = 0;

    while index < args.len() {
        let argument = &args[index];
        let (name, inline_value) = match argument.split_once('=') {
            Some((name, value)) => (name, Some(value)),
            None => (argument.as_str(), None),
        };

        match name {
            "-h" | "--help" => {
                print!("{HELP}");
                return Ok(());
            }
            "-V" | "--version" => {
                println!("gerber2ryp {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            "--no-svg-previews" => {
                options.write_svg_previews = false;
            }
            "--pcb2gcode" => {
                let value = value_for(&args, &mut index, inline_value, name)?;
                options.pcb2gcode = Some(PathBuf::from(value));
            }
            "--line-interval" => {
                let value = value_for(&args, &mut index, inline_value, name)?;
                options.line_interval_mm = parse_positive(value, name)?;
            }
            "--sample-interval" => {
                let value = value_for(&args, &mut index, inline_value, name)?;
                options.sample_interval_mm = parse_positive(value, name)?;
            }
            _ if name.starts_with('-') => {
                return Err(format!("unknown option '{name}'; try --help").into());
            }
            _ => positional.push(PathBuf::from(argument)),
        }
        index += 1;
    }

    if positional.len() != 2 {
        return Err("expected <GERBER_DIR> <OUTPUT.ryp>; try --help".into());
    }

    options.uid_seed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos() as u64;

    let output = &positional[1];
    let summary = build_project(&positional[0], output, &options)?;

    println!("Wrote {}", output.display());
    for layer in summary.layers {
        println!(
            "  {:13} {} geometry commands, {} step(s)",
            layer.kind.label(),
            layer.geometry_commands,
            layer.steps
        );
    }
    Ok(())
}

fn value_for<'a>(
    args: &'a [String],
    index: &mut usize,
    inline: Option<&'a str>,
    name: &str,
) -> Result<&'a str> {
    if let Some(value) = inline {
        return Ok(value);
    }
    *index += 1;
    args.get(*index)
        .map(String::as_str)
        .ok_or_else(|| format!("{name} requires a value").into())
}

fn parse_positive(value: &str, name: &str) -> Result<f64> {
    let value = value
        .parse::<f64>()
        .map_err(|_| format!("{name} expects a number, got '{value}'"))?;
    if !value.is_finite() || value <= 0.0 {
        return Err(format!("{name} must be a finite positive number").into());
    }
    Ok(value)
}
