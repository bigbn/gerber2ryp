//! Minimal Excellon drill file reader for pin-hole rendering.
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

use crate::Result;
use std::fs;
use std::io;
use std::path::Path;

/// A single drill hole.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DrillHole {
    /// X coordinate in millimetres.
    pub x_mm: f64,
    /// Y coordinate in millimetres.
    pub y_mm: f64,
    /// Tool (drill-bit) diameter in millimetres.
    pub diameter_mm: f64,
}

/// Drill file format specifier `%FSLAX..Y..*%`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Format {
    leading_zero: bool,
    integer_digits: u32,
    decimal_digits: u32,
}

fn parse_format(text: &str) -> Format {
    for line in text.lines() {
        let line = line.trim();
        let Some(rest) = line.strip_prefix("%FSLAX") else {
            continue;
        };
        let digits: String = rest.chars().take_while(|ch| ch.is_ascii_digit()).collect();
        if digits.len() == 2 {
            return Format {
                leading_zero: true,
                integer_digits: digits
                    .chars()
                    .nth(0)
                    .and_then(|ch| ch.to_digit(10))
                    .unwrap_or(4),
                decimal_digits: digits
                    .chars()
                    .nth(1)
                    .and_then(|ch| ch.to_digit(10))
                    .unwrap_or(6),
            };
        }
    }
    // KiCad default
    Format {
        leading_zero: true,
        integer_digits: 4,
        decimal_digits: 6,
    }
}

/// Parse a numeric field from an Excellon coordinate. The format `4.6`
/// means the field is 10 digits wide; a value `84500000` represents 84.500000.
fn parse_field(text: &str, decimals: u32) -> f64 {
    let trimmed = text.trim();
    let negative = trimmed.starts_with('-');
    let body = trimmed.strip_prefix('-').unwrap_or(trimmed);
    // Remove the decimal point and trailing zeros, then parse as integer.
    // KiCad format 4.6: 84500000 → 84.500000 mm
    let digits: String = body
        .chars()
        .filter(|c| c.is_ascii_digit())
        .collect();
    let raw: i64 = digits.parse::<i64>().unwrap_or(0);
    let value = raw as f64 / 10_f64.powi(decimals as i32);
    if negative { -value } else { value }
}

/// Extract drill holes from an Excellon-format file.
///
/// Supports `T` tool definitions (`T01 D6.350000`) and `X/Y/D` coordinate
/// placement blocks (`X123450Y-123400D02*`). Tool index `D02` is resolved
/// to the diameter from the corresponding `T02` definition.
pub fn drill_holes(text: &str) -> Result<Vec<DrillHole>> {
    let format = parse_format(text);

    // First pass: collect tool definitions (tool index → diameter in mm)
    let mut tool_diameters: Vec<f64> = vec![0.0]; // index 0 unused
    for line in text.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix('T') {
            if let Some((name, rest)) = rest.split_once(' ') {
                if let Ok(idx) = name.parse::<usize>() {
                    if let Some((_, d_raw)) = rest.split_once('D') {
                        let d = parse_field(d_raw, format.decimal_digits);
                        if idx >= tool_diameters.len() {
                            tool_diameters.resize(idx + 1, 0.0);
                        }
                        tool_diameters[idx] = d;
                    }
                }
            }
        }
    }

    // Second pass: place holes
    let mut holes = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix('X') {
            if let Some((x_raw, rest)) = rest.split_once('Y') {
                if let Some((y_raw, rest)) = rest.split_once('D') {
                    let x = parse_field(x_raw, format.decimal_digits);
                    let y = parse_field(y_raw, format.decimal_digits);
                    let idx_raw = rest.strip_suffix('*').unwrap_or(rest);
                    if let Ok(idx) = idx_raw.trim().parse::<usize>() {
                        if idx < tool_diameters.len() {
                            let diameter = tool_diameters[idx];
                            if diameter > 0.0 {
                                holes.push(DrillHole {
                                    x_mm: x,
                                    y_mm: y,
                                    diameter_mm: diameter,
                                });
                            }
                        }
                    }
                }
            }
        }
    }

    Ok(holes)
}

/// Find `*-Drill_Drill.drl` or `*-Drill_Drill.txt` in a directory.
pub fn find_drill_file(dir: &Path) -> Result<std::path::PathBuf> {
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        let name = path
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or("");
        if name.contains("-Drill_Drill.")
            && (name.ends_with(".drl") || name.ends_with(".txt"))
        {
            return Ok(path);
        }
    }
    Err(io::Error::new(
        io::ErrorKind::NotFound,
        format!("no *-Drill_Drill.drl or *.txt in {}", dir.display()),
    )
    .into())
}

/// Parse the drill file from the given directory. Returns None if absent.
pub fn load_drill_holes(dir: &Path) -> Result<Option<Vec<DrillHole>>> {
    let path = find_drill_file(dir)?;
    let text = fs::read_to_string(&path)?;
    Ok(Some(drill_holes(&text)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DRILL_FILE: &str = "\
T01 D3.200000*\n\
T02 D1.600000*\n\
T03 D0.800000*\n\
X84500000Y-113500000D02*\n\
X155000000Y-63500000D03*\n\
X10000000Y-88500000D01*\n\
M30*\n";

    #[test]
    fn parses_drill_holes() {
        let holes = drill_holes(DRILL_FILE).unwrap();
        assert_eq!(holes.len(), 3);
        assert_eq!(holes[0].x_mm, 84.5);
        assert_eq!(holes[0].y_mm, -113.5);
        assert_eq!(holes[0].diameter_mm, 1.6);
        assert_eq!(holes[1].diameter_mm, 0.8);
        assert_eq!(holes[2].diameter_mm, 3.2);
    }

    #[test]
    fn defaults_to_46_format() {
        let format = parse_format("G04 no format*\n");
        assert_eq!(format.integer_digits, 4);
        assert_eq!(format.decimal_digits, 6);
    }
}
