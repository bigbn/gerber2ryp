//! Convert KiCad Gerbers into a Rayforge `.ryp` project.
//!
//! The converter intentionally targets the paint-etch workflow:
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
//!
//! - black raster pixels: laser on, paint removed, copper will be etched away;
//! - white raster pixels: laser off, paint kept, copper stays protected.
//!
//! `pcb2gcode` is still used to rasterise the filled Gerber polygons, but all
//! Rayforge project structure, SVG masks and geometry are produced here.

pub mod build;
pub mod drill;
pub mod gerber;
pub mod pcb2gcode;
pub mod project;
pub mod svg;

/// pcb2gcode writes SVG viewBox coordinates at 2000 dots per inch.
pub const DOTS_PER_MM: f64 = 2000.0 / 25.4;

/// Convenience alias used throughout the crate.
pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

/// 3×3 affine matrix stored in Rayforge projects.
pub type Matrix3 = [[f64; 3]; 3];

/// Layers supported by the converter.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LayerKind {
    /// Front copper, exported with an inverted paint-removal mask.
    Front,
    /// Back copper, exported with an inverted paint-removal mask.
    Back,
    /// Board outline, exported as a vector contour step only.
    Outline,
}

impl LayerKind {
    /// pcb2gcode option name and output file suffix.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Front => "front",
            Self::Back => "back",
            Self::Outline => "outline",
        }
    }

    /// Human-readable layer name used in the Rayforge project.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Front => "Front Copper",
            Self::Back => "Back Copper",
            Self::Outline => "Board Outline",
        }
    }

    /// Layer colour used in the Rayforge UI.
    #[must_use]
    pub const fn color(self) -> &'static str {
        match self {
            Self::Front => "#00ccff",
            Self::Back => "#ffaa00",
            Self::Outline => "#ff0000",
        }
    }

    /// Whether this layer gets an inverted raster paint mask.
    #[must_use]
    pub const fn is_copper(self) -> bool {
        !matches!(self, Self::Outline)
    }
}

pub use build::{
    build_project, build_project_from_inputs, normalization_matrix, BuildOptions, BuildSummary,
    LayerInput, LayerSummary,
};
pub use gerber::Board;
pub use svg::SvgDocument;
