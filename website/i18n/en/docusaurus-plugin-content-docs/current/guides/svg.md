---
sidebar_position: 3
title: SVG
---

# SVG

Parse input with `usvg`, create a Canvas at the intended extent, and call `push_svg` or `push_svg_with_options`. `SvgOptions` controls the base affine and curve tolerance.

Lowering is transactional: unsupported semantics return `SvgError` before modifying the destination Canvas. SVG paths, paint servers, raster images, text, masks, and filters then use the same Tileink pipeline as manually recorded content. Run `scripts/ps1/run_svg_tests.ps1` for the complete native/portable pixel suite.

For small UI glyphs, opt into `SvgOptions { pixel_grid: PixelGrid::new(effective_dpi),
..Default::default() }`. The effective DPI includes any final uniform ancestor scale, and the
final canvas origin must be on a physical pixel boundary. Axis-aligned fill edges and ordinary
stroke centerlines are fitted after the SVG transform; stroke widths round to whole physical
pixels with a one-pixel minimum. Curves and diagonal segments remain antialiased. Rotation, skew
and nonuniform scaling preserve exact geometry. Pattern tiles, embedded images, and filter image
buffers retain their independent coordinate systems. Keep `pixel_grid: None` for illustrations,
plots, and exact SVG reference rendering. This opt-in addresses blurry UI glyph coverage without
changing general SVG semantics.

Manually recorded primitives share the same fitter. `PixelGrid::fill_polygon([Point; N], transform)`
fits a closed polygon, `stroke_line([Point; 2], &Stroke, transform)` fits line endpoints and stroke
width, and `stroke_width` fits only the width of curved/SDF primitives. Fixed vertices use stack
storage without creating and reconstructing a path; transform and edge semantics match
`fill_path` / `stroke_path`.

Pass `&usvg::Resolvers::default()` as the third argument to `usvg::Tree::from_data`. Filter inputs follow document order. Blur and dilation inherit their input subregion by default. Set `x`, `y`, `width` and `height` explicitly to allow the effect to extend beyond it.
