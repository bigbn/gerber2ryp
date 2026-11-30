//! Small SVG reader for pcb2gcode output and inverted mask generation.

use crate::gerber::Board;
use crate::{LayerKind, Matrix3, Result};
use std::io;

/// Absolute SVG drawing commands used for Rayforge geometry.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PathCommand {
    /// Move to a new sub-path.
    Move(f64, f64),
    /// Draw a line to a point.
    Line(f64, f64),
    /// Close the current sub-path.
    Close,
}

/// One original `<path>` and its parsed commands.
#[derive(Clone, Debug)]
pub struct SvgPath {
    /// Verbatim path data, kept for the inverted mask.
    pub data: String,
    /// Parsed absolute drawing commands.
    pub commands: Vec<PathCommand>,
}

/// A parsed pcb2gcode SVG.
#[derive(Clone, Debug)]
pub struct SvgDocument {
    /// Verbatim source SVG, used for non-inverted layers.
    pub original: String,
    /// Width and height from `viewBox`, in SVG dots.
    pub viewbox: (f64, f64),
    /// Original `<g>` blocks, kept verbatim for even-odd holes.
    pub groups: Vec<String>,
    /// All paths in document order.
    pub paths: Vec<SvgPath>,
}

impl SvgDocument {
    /// Parse an SVG document.
    ///
    /// # Errors
    ///
    /// Returns an error for malformed SVG or unsupported path commands.
    pub fn parse(text: &str) -> Result<Self> {
        let (open_end, close_start) = svg_bounds(text)?;
        let header = &text[..open_end];
        let inner = &text[open_end..close_start];
        let viewbox = parse_viewbox(header)?;
        let (groups, paths) = parse_groups(inner)?;
        Ok(Self {
            original: text.to_string(),
            viewbox,
            groups,
            paths,
        })
    }

    /// All drawing commands in document order.
    #[must_use]
    pub fn commands(&self) -> Vec<PathCommand> {
        self.paths
            .iter()
            .flat_map(|path| path.commands.iter().copied())
            .collect()
    }

    /// First drawable point in SVG coordinates.
    ///
    /// # Errors
    ///
    /// Returns an error when the document has no drawable commands.
    pub fn first_point(&self) -> Result<(f64, f64)> {
        self.commands()
            .into_iter()
            .find_map(|command| match command {
                PathCommand::Move(x, y) | PathCommand::Line(x, y) => Some((x, y)),
                PathCommand::Close => None,
            })
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    "SVG contains no drawable commands",
                )
                .into()
            })
    }
}

fn svg_bounds(text: &str) -> Result<(usize, usize)> {
    let start = text
        .find("<svg")
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "missing <svg> element"))?;
    let open_end = text[start..]
        .find('>')
        .map(|offset| start + offset + 1)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "unterminated <svg> tag"))?;
    let close_start = text[open_end..]
        .rfind("</svg>")
        .map(|offset| open_end + offset)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "missing </svg>"))?;
    Ok((open_end, close_start))
}

fn parse_viewbox(header: &str) -> Result<(f64, f64)> {
    if let Some(value) = attribute(header, "viewBox") {
        let numbers = all_numbers(&value);
        if numbers.len() >= 4 {
            return Ok((numbers[2], numbers[3]));
        }
    }
    let width = attribute(header, "width")
        .and_then(|value| first_number(&value))
        .unwrap_or(1.0);
    let height = attribute(header, "height")
        .and_then(|value| first_number(&value))
        .unwrap_or(1.0);
    Ok((width, height))
}

fn parse_groups(inner: &str) -> Result<(Vec<String>, Vec<SvgPath>)> {
    let mut groups = Vec::new();
    let mut paths = Vec::new();
    let mut cursor = 0;

    while let Some(relative) = inner[cursor..].find("<g") {
        let start = cursor + relative;
        let tag_end = inner[start..]
            .find('>')
            .map(|offset| start + offset + 1)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "unterminated <g> tag"))?;
        let end = inner[tag_end..]
            .find("</g>")
            .map(|offset| tag_end + offset + 4)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "missing </g>"))?;
        let group = inner[start..end].to_string();
        paths.extend(paths_in(&group)?);
        groups.push(group);
        cursor = end;
    }

    if groups.is_empty() {
        paths = paths_in(inner)?;
        groups.push(inner.to_string());
    }
    Ok((groups, paths))
}

fn paths_in(fragment: &str) -> Result<Vec<SvgPath>> {
    let mut result = Vec::new();
    let mut cursor = 0;
    while let Some(relative) = fragment[cursor..].find("<path") {
        let start = cursor + relative;
        let end = fragment[start..]
            .find('>')
            .map(|offset| start + offset + 1)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "unterminated <path> tag"))?;
        let tag = &fragment[start..end];
        if let Some(data) = attribute(tag, "d") {
            result.push(SvgPath {
                commands: parse_path_data(&data)?,
                data,
            });
        }
        cursor = end;
    }
    Ok(result)
}

/// Parse an SVG path `d` attribute into absolute commands.
///
/// Supports `M`, `L`, `H`, `V`, `Z` and their relative forms. pcb2gcode emits
/// only absolute `M`/`L`/`Z`, but the extra commands make the parser useful for
/// other SVGs without adding curve approximation.
///
/// # Errors
///
/// Returns an error on malformed numbers or unsupported commands such as arcs.
pub fn parse_path_data(data: &str) -> Result<Vec<PathCommand>> {
    let chars: Vec<char> = data.chars().collect();
    let mut index = 0;
    let mut current = (0.0_f64, 0.0_f64);
    let mut start = (0.0_f64, 0.0_f64);
    let mut active: Option<(char, bool)> = None;
    let mut result = Vec::new();

    loop {
        skip_separators(&chars, &mut index);
        if index >= chars.len() {
            break;
        }
        let ch = chars[index];
        if ch.is_ascii_alphabetic() {
            index += 1;
            let command = ch.to_ascii_lowercase();
            let relative = ch.is_ascii_lowercase();
            if command == 'z' {
                result.push(PathCommand::Close);
                current = start;
                active = None;
                continue;
            }
            if !matches!(command, 'm' | 'l' | 'h' | 'v') {
                return Err(invalid_data(format!("unsupported SVG path command '{ch}'")));
            }
            active = Some((command, relative));
        }

        let (command, relative) =
            active.ok_or_else(|| invalid_data("SVG path data starts with a coordinate"))?;
        match command {
            'm' | 'l' => {
                let x = parse_number(&chars, &mut index)?;
                let y = parse_number(&chars, &mut index)?;
                let (x, y) = if relative {
                    (current.0 + x, current.1 + y)
                } else {
                    (x, y)
                };
                if command == 'm' {
                    result.push(PathCommand::Move(x, y));
                    current = (x, y);
                    start = (x, y);
                    active = Some(('l', relative));
                } else {
                    result.push(PathCommand::Line(x, y));
                    current = (x, y);
                }
            }
            'h' => {
                let x = parse_number(&chars, &mut index)?;
                current.0 = if relative { current.0 + x } else { x };
                result.push(PathCommand::Line(current.0, current.1));
            }
            'v' => {
                let y = parse_number(&chars, &mut index)?;
                current.1 = if relative { current.1 + y } else { y };
                result.push(PathCommand::Line(current.0, current.1));
            }
            _ => unreachable!("validated above"),
        }
    }

    Ok(result)
}

/// Build the inverted full-board paint mask used by Rayforge's raster step.
#[must_use]
pub fn inverted_svg(
    document: &SvgDocument,
    layer: LayerKind,
    norm: Matrix3,
    board: Board,
) -> String {
    let mut body = String::new();
    for group in &document.groups {
        body.push_str(&recolor_svg(group, "#ffffff", "none"));
        body.push('\n');
    }

    if layer == LayerKind::Back {
        // norm maps source SVG dots to normalized board space; converting to
        // the new full-board SVG is a pure 1:1 translation in dots.
        let tx = norm[0][2] * board.width_mm * crate::DOTS_PER_MM;
        let ty = (1.0 - norm[1][2]) * board.height_mm * crate::DOTS_PER_MM;
        body = format!(
            "<g transform=\"matrix(1 0 0 1 {} {})\">\n{body}</g>",
            fmt_num(tx),
            fmt_num(ty)
        );
    }
    let body = body.trim_end();

    let width = fmt_num(board.width_mm * crate::DOTS_PER_MM);
    let height = fmt_num(board.height_mm * crate::DOTS_PER_MM);
    let board_w = fmt_num(board.width_mm);
    let board_h = fmt_num(board.height_mm);
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <svg xmlns=\"http://www.w3.org/2000/svg\" \
         width=\"{board_w}\" height=\"{board_h}\" \
         viewBox=\"0 0 {width} {height}\" version=\"1.1\">\n\
         <rect x=\"0\" y=\"0\" width=\"{width}\" height=\"{height}\" \
         fill=\"#000000\"/>\n\
         {body}\n</svg>\n"
    )
}

fn fmt_num(value: f64) -> String {
    let value = if value.abs() < 1e-9 { 0.0 } else { value };
    let text = format!("{value:.6}");
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// Change `fill` and `stroke` presentation attributes without touching paths.
#[must_use]
pub fn recolor_svg(text: &str, fill: &str, stroke: &str) -> String {
    let styles = transform_attribute(text, "style", |value| recolor_style(value, fill, stroke));
    let fills = transform_attribute(&styles, "fill", |_| fill.to_string());
    transform_attribute(&fills, "stroke", |_| stroke.to_string())
}

fn recolor_style(style: &str, fill: &str, stroke: &str) -> String {
    style
        .split(';')
        .map(|declaration| {
            let Some((name, _)) = declaration.split_once(':') else {
                return declaration.to_string();
            };
            match name.trim() {
                "fill" => format!("fill:{fill}"),
                "stroke" => format!("stroke:{stroke}"),
                _ => declaration.to_string(),
            }
        })
        .collect::<Vec<_>>()
        .join(";")
}

fn transform_attribute(text: &str, name: &str, replacement: impl Fn(&str) -> String) -> String {
    let chars: Vec<char> = text.chars().collect();
    let needle: Vec<char> = name.chars().collect();
    let mut output = String::with_capacity(text.len());
    let mut index = 0;

    while index < chars.len() {
        if matches_at(&chars, index, &needle)
            && (index == 0 || chars[index - 1].is_ascii_whitespace())
        {
            let mut cursor = index + needle.len();
            while cursor < chars.len() && chars[cursor].is_ascii_whitespace() {
                cursor += 1;
            }
            if chars.get(cursor) == Some(&'=') {
                cursor += 1;
                while cursor < chars.len() && chars[cursor].is_ascii_whitespace() {
                    cursor += 1;
                }
                if let Some(quote @ ('"' | '\'')) = chars.get(cursor).copied() {
                    let value_start = cursor + 1;
                    let mut value_end = value_start;
                    while value_end < chars.len() && chars[value_end] != quote {
                        value_end += 1;
                    }
                    let value: String = chars[value_start..value_end].iter().collect();
                    output.push_str(name);
                    output.push_str("=\"");
                    output.push_str(&replacement(&value));
                    output.push('"');
                    index = (value_end + 1).min(chars.len());
                    continue;
                }
            }
        }
        output.push(chars[index]);
        index += 1;
    }
    output
}

fn matches_at(chars: &[char], index: usize, needle: &[char]) -> bool {
    index + needle.len() <= chars.len() && chars[index..index + needle.len()] == *needle
}

fn skip_separators(chars: &[char], index: &mut usize) {
    while *index < chars.len() && (chars[*index].is_ascii_whitespace() || chars[*index] == ',') {
        *index += 1;
    }
}

fn parse_number(chars: &[char], index: &mut usize) -> Result<f64> {
    skip_separators(chars, index);
    let start = *index;
    if chars.get(*index) == Some(&'-') || chars.get(*index) == Some(&'+') {
        *index += 1;
    }
    let mut digits = 0;
    while chars.get(*index).is_some_and(|ch| ch.is_ascii_digit()) {
        *index += 1;
        digits += 1;
    }
    if chars.get(*index) == Some(&'.') {
        *index += 1;
        while chars.get(*index).is_some_and(|ch| ch.is_ascii_digit()) {
            *index += 1;
            digits += 1;
        }
    }
    if digits == 0 {
        return Err(invalid_data("expected number in SVG path data"));
    }
    if matches!(chars.get(*index), Some('e' | 'E')) {
        *index += 1;
        if matches!(chars.get(*index), Some('+' | '-')) {
            *index += 1;
        }
        while chars.get(*index).is_some_and(|ch| ch.is_ascii_digit()) {
            *index += 1;
        }
    }
    let value: String = chars[start..*index].iter().collect();
    value
        .parse::<f64>()
        .map_err(|error| invalid_data(error.to_string()))
}

fn all_numbers(text: &str) -> Vec<f64> {
    let chars: Vec<char> = text.chars().collect();
    let mut index = 0;
    let mut values = Vec::new();
    while index < chars.len() {
        skip_separators(&chars, &mut index);
        if index >= chars.len() {
            break;
        }
        match parse_number(&chars, &mut index) {
            Ok(value) => values.push(value),
            Err(_) => break,
        }
    }
    values
}

fn first_number(text: &str) -> Option<f64> {
    all_numbers(text).into_iter().next()
}

fn attribute(tag: &str, name: &str) -> Option<String> {
    let chars: Vec<char> = tag.chars().collect();
    let needle: Vec<char> = name.chars().collect();
    let mut index = 0;
    while index + needle.len() <= chars.len() {
        if matches_at(&chars, index, &needle)
            && (index == 0 || chars[index - 1].is_ascii_whitespace())
        {
            let mut cursor = index + needle.len();
            while cursor < chars.len() && chars[cursor].is_ascii_whitespace() {
                cursor += 1;
            }
            if chars.get(cursor) == Some(&'=') {
                cursor += 1;
                while cursor < chars.len() && chars[cursor].is_ascii_whitespace() {
                    cursor += 1;
                }
                if let Some(quote @ ('"' | '\'')) = chars.get(cursor).copied() {
                    let start = cursor + 1;
                    let mut end = start;
                    while end < chars.len() && chars[end] != quote {
                        end += 1;
                    }
                    return Some(chars[start..end].iter().collect());
                }
            }
        }
        index += 1;
    }
    None
}

fn invalid_data(message: impl Into<String>) -> Box<dyn std::error::Error + Send + Sync> {
    io::Error::new(io::ErrorKind::InvalidData, message.into()).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_absolute_relative_and_implicit_commands() {
        let commands = parse_path_data("M1,2 3 4 L5e1 -6 H7 V8 Z").unwrap();
        assert_eq!(
            commands,
            vec![
                PathCommand::Move(1.0, 2.0),
                PathCommand::Line(3.0, 4.0),
                PathCommand::Line(50.0, -6.0),
                PathCommand::Line(7.0, -6.0),
                PathCommand::Line(7.0, 8.0),
                PathCommand::Close,
            ]
        );
    }

    #[test]
    fn parses_relative_moves() {
        let commands = parse_path_data("m10 20 l1 2 3 4 z").unwrap();
        assert_eq!(
            commands,
            vec![
                PathCommand::Move(10.0, 20.0),
                PathCommand::Line(11.0, 22.0),
                PathCommand::Line(14.0, 26.0),
                PathCommand::Close,
            ]
        );
    }

    #[test]
    fn rejects_arcs() {
        assert!(parse_path_data("M0 0 A1 1 0 0 1 2 2").is_err());
    }

    const SVG: &str = r#"<svg width="70.5" height="50" viewBox="0 0 5551 3937">
<g fill-rule="evenodd"><path d="M1,2 L3,4 L1,2 z" style="fill:rgb(33,1,197);stroke:rgb(0,0,0);stroke-width:2"/></g>
</svg>"#;

    #[test]
    fn parses_document_and_keeps_groups() {
        let doc = SvgDocument::parse(SVG).unwrap();
        assert_eq!(doc.viewbox, (5551.0, 3937.0));
        assert_eq!(doc.groups.len(), 1);
        assert_eq!(doc.paths.len(), 1);
        assert_eq!(doc.first_point().unwrap(), (1.0, 2.0));
    }

    #[test]
    fn recolor_preserves_fill_rule_and_other_style_fields() {
        let colored = recolor_svg(SVG, "#ffffff", "none");
        assert!(colored.contains("fill-rule=\"evenodd\""));
        assert!(colored.contains("fill:#ffffff"));
        assert!(colored.contains("stroke:none"));
        assert!(colored.contains("stroke-width:2"));
        assert!(!colored.contains("rgb("));
    }
}
