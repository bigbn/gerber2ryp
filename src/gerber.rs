//! Minimal Gerber coordinate reader used for Edge_Cuts bounds.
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

/// Board bounds derived from the Edge_Cuts Gerber.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Board {
    /// Board width in millimetres.
    pub width_mm: f64,
    /// Board height in millimetres.
    pub height_mm: f64,
    /// Minimum Gerber X in millimetres.
    pub x_min_mm: f64,
    /// Minimum Gerber Y in millimetres.
    pub y_min_mm: f64,
}

impl Board {
    /// Maximum Gerber X in millimetres.
    #[must_use]
    pub const fn x_max_mm(self) -> f64 {
        self.x_min_mm + self.width_mm
    }

    /// Maximum Gerber Y in millimetres.
    #[must_use]
    pub const fn y_max_mm(self) -> f64 {
        self.y_min_mm + self.height_mm
    }
}

/// Read the number of decimal digits from `%FSLAX..Y..*%`.
///
/// KiCad defaults to `4.6`, which is returned when no format is declared.
fn decimal_digits(text: &str) -> u32 {
    for line in text.lines() {
        let line = line.trim();
        let Some(rest) = line.strip_prefix("%FSLAX") else {
            continue;
        };
        let digits: String = rest.chars().take_while(|ch| ch.is_ascii_digit()).collect();
        if digits.len() == 2 {
            return digits
                .chars()
                .nth(1)
                .and_then(|ch| ch.to_digit(10))
                .unwrap_or(6);
        }
    }
    6
}

/// Extract all explicit `X..Y..D..*` coordinates in millimetres.
fn coordinates(text: &str, decimals: u32) -> Vec<(f64, f64)> {
    let scale = 10_f64.powi(decimals as i32);
    let mut points = Vec::new();

    for line in text.lines() {
        let line = line.trim();
        let Some(after_x) = line.strip_prefix('X') else {
            continue;
        };
        let Some((x_raw, after_y)) = after_x.split_once('Y') else {
            continue;
        };
        let y_raw: String = after_y
            .chars()
            .take_while(|ch| ch.is_ascii_digit() || *ch == '-')
            .collect();
        if y_raw.is_empty() {
            continue;
        }
        let (Ok(x), Ok(y)) = (x_raw.parse::<i64>(), y_raw.parse::<i64>()) else {
            continue;
        };
        points.push((x as f64 / scale, y as f64 / scale));
    }

    points
}

/// Build board bounds from an Edge_Cuts Gerber file.
///
/// # Errors
///
/// Returns an error if the file cannot be read or contains no coordinates.
pub fn board_from_gerber(path: &Path) -> Result<Board> {
    let text = fs::read_to_string(path)?;
    let points = coordinates(&text, decimal_digits(&text));
    if points.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("no X/Y coordinates in {}", path.display()),
        )
        .into());
    }

    let mut x_min = f64::INFINITY;
    let mut x_max = f64::NEG_INFINITY;
    let mut y_min = f64::INFINITY;
    let mut y_max = f64::NEG_INFINITY;
    for (x, y) in points {
        x_min = x_min.min(x);
        x_max = x_max.max(x);
        y_min = y_min.min(y);
        y_max = y_max.max(y);
    }

    Ok(Board {
        width_mm: x_max - x_min,
        height_mm: y_max - y_min,
        x_min_mm: x_min,
        y_min_mm: y_min,
    })
}

/// Find `*Edge_Cuts.gbr` in a directory.
///
/// # Errors
///
/// Returns an error when no Edge_Cuts Gerber is present.
pub fn find_edge_cuts(dir: &Path) -> Result<std::path::PathBuf> {
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        let name = path.file_name().and_then(|value| value.to_str());
        if name.is_some_and(|name| name.ends_with("-Edge_Cuts.gbr")) {
            return Ok(path);
        }
    }
    Err(io::Error::new(
        io::ErrorKind::NotFound,
        format!("no *-Edge_Cuts.gbr in {}", dir.display()),
    )
    .into())
}

/// Find `*-<suffix>.gbr` in a directory.
///
/// # Errors
///
/// Returns an error when the requested Gerber is absent.
pub fn find_gerber(dir: &Path, suffix: &str) -> Result<std::path::PathBuf> {
    let expected = format!("-{suffix}.gbr");
    let mut matches: Vec<_> = fs::read_dir(dir)?
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|value| value.to_str())
                .is_some_and(|name| name.ends_with(&expected))
        })
        .collect();
    matches.sort();
    matches.into_iter().next().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            format!("no *{expected} in {}", dir.display()),
        )
        .into()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const EDGE: &str = "%FSLAX46Y46*%\n\
                       X84500000Y-113500000D02*\n\
                       X155000000Y-113500000D01*\n\
                       X155000000Y-63500000D01*\n\
                       X84500000Y-63500000D01*\n\
                       X84500000Y-113500000D01*\n\
                       M02*\n";

    #[test]
    fn parses_coordinates_and_format() {
        assert_eq!(decimal_digits(EDGE), 6);
        let points = coordinates(EDGE, 6);
        assert_eq!(points.len(), 5);
        assert_eq!(points[0], (84.5, -113.5));
        assert_eq!(points[2], (155.0, -63.5));
    }

    #[test]
    fn defaults_to_six_decimal_digits() {
        assert_eq!(decimal_digits("G04 no format*\n"), 6);
    }
}
