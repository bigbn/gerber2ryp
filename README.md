# gerber2ryp

![100% Vibecoded](https://img.shields.io/badge/100%25-Vibecoded-ff69b4?style=for-the-badge)



Repository: <https://github.com/bigbn/gerber2ryp>

Convert KiCad Gerbers directly into a [Rayforge](https://github.com/rayforge/rayforge)
`.ryp` project with a ready-to-run **paint-etch** workflow.

The converter keeps the fast path: `pcb2gcode` rasterises filled Gerber
polygons, and this Rust tool builds the SVG masks, geometry, normalization
matrices and workflow steps. It writes a single ZIP archive with
`project.json`, exactly what Rayforge expects.

## Workflow convention

| Layer | Workflow step | Raster polarity |
| --- | --- | --- |
| Front copper | one `EngraveStep` — `Front Copper - paint removal mask` | black = laser on (remove paint), white = keep paint |
| Back copper | one `EngraveStep` — `Back Copper - paint removal mask` | same inversion, aligned with pcb2gcode's X mirror |
| Board outline | one `ContourStep` — `Cut board outline` | vector only, no raster engraving |

Copper masks are full-board SVGs: a black `#000000` background plus the
original filled polygons recoloured to white. The original `<path d="…">`
data and `<g fill-rule="evenodd">` groups are reused verbatim, so holes in
pads are not lost.

## Result

| KiCad (до) | Rayforge (после) |
| --- | --- |
| ![KiCad](kikad-sample.png) | ![Rayforge](rayforge-sample.png)

## Requirements

- Rust 1.85 or newer (only for building from source).
- `pcb2gcode` on `PATH`, or set `PCB2GCODE=/path/to/pcb2gcode`, or pass
  `--pcb2gcode`.

Dependencies are deliberately small: `serde_json`, `base64` and `zip`.
CLI parsing, UID generation, Gerber bounds, SVG parsing/masking and G-code
alignment are implemented in-tree without additional crates.

## Install

```sh
cargo install --path .
```

Or build a release binary:

```sh
cargo build --release
./target/release/gerber2ryp --help
```

## Usage

```sh
gerber2ryp <GERBER_DIR> <OUTPUT.ryp> [OPTIONS]
```

Example:

```sh
gerber2ryp ../soundlight soundlight.ryp \
  --pcb2gcode ../pcb2gcode-3.1.0/build/pcb2gcode
```

> ⚠️ **Tested pcb2gcode version:** 3.1.0. Other versions may produce
> slightly different SVG output (different command formats, coordinate
> rounding, or layer naming) and could require adjustments to the parser.

Options:

| Option | Default | Meaning |
| --- | --- | --- |
| `--pcb2gcode <PATH>` | auto | Explicit pcb2gcode binary |
| `--line-interval <MM>` | `0.025` | Raster line spacing |
| `--sample-interval <MM>` | `0.01` | Raster sample spacing |
| `--no-svg-previews` | off | Do not write SVG copies next to the project |
| `-h`, `--help` | | Print help |
| `-V`, `--version` | | Print version |

The tool looks for `*-F_Cu.gbr`, `*-B_Cu.gbr` and `*-Edge_Cuts.gbr` in the
Gerber directory. Missing copper layers are skipped with a warning; missing
Edge_Cuts is an error because it defines the board size.

By default the embedded SVGs are also written next to the output as
`<stem>_front.svg`, `<stem>_back.svg` and `<stem>_outline.svg`.

## What is stored in the project

- `source_segment.pristine_geometry` — absolute `M`/`L` commands parsed from
  the pcb2gcode SVG (no curve approximation for its output).
- `source_segment.normalization_matrix` — front/outline map SVG dots directly
  to board space; back uses the first SVG point and the first G-code move to
  reproduce pcb2gcode's X mirror.
- `workpiece.matrix` — board width/height in millimetres.
- `layer.children` — workpiece first, then workflow with its single step.
- `assets` — stock asset plus one SVG source asset per layer.

## Development

```sh
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test --all-targets
cargo build --release
```

The integration tests build a complete `.ryp` from small fixtures and inspect
the resulting JSON and embedded SVG masks. They do **not** require
`pcb2gcode`, so CI stays fast and deterministic.

## License

GPL-2.0-only. See [LICENSE](LICENSE).
