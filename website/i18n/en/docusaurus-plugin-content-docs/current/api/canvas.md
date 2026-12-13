---
sidebar_position: 2
title: Canvas API
---

# `Canvas`

## Primitive batches

Use `push_rects(rects, radius, paint)`, `push_circles(circles, paint)`,
`push_lines(lines, paint)`, `push_polyline(points, width, cap, paint)` or
`push_candlesticks(candles, paint)` to share paint encoding across a slice of
primitives. Each draw retains its own geometry, painter order and editable handle.

`DrawBatch::len`, `is_empty` and `get(index)` count emitted draws, skipping empty
segments. Canvas reset invalidates earlier handles. A polyline caps each segment
independently, so translucent segments can overlap. Use a stroked path for joins.

## Lifetime and composition

- `new(width, height, scale_factor)` creates a logical scene.
- `CanvasSurface::from_physical((width, height), scale)?` preserves native backing pixels and fractional logical points. For example, 13×7 pixels at 2× DPR remains exactly 13×7 pixels and reports a 6.5×3.5 logical viewport. `Canvas::with_surface(surface)` and `reset_to_surface(surface)` consume this validated record; `surface()` returns it. Do not reconstruct backing pixels through rounded logical integers.
- `CanvasSurface::from_logical` preserves authored integer logical dimensions and rounds its backing allocation outward. Both surface constructors reject invalid scales and unrepresentable extents. The infallible `Canvas::new` and `reset_for_surface` panic for those programming errors; reset validates before mutation. `logical_size()` returns `(f64, f64)`.
- `scale_factor`, `logical_size`, `physical_size`, `physical_width`, and `physical_height` query extent.
- `is_closed_for_append` verifies that every layer was popped; `reset` clears reusable storage, while `reset_for_surface` validates a finite positive scale and then retargets the logical extent and scale without discarding vector capacity. Validation failure leaves the Canvas unchanged.
- `append(other, position)` translates a child; `append_transformed(other, Affine)` supports full affine placement. Pure translations use the single-pass merge when the child has no nested scale, rotation, or skew. Otherwise Tileink composes the affine directly into destination records so the child transform cannot scale or rotate the parent translation, without allocating a temporary Canvas or copying the scene twice.

## Draw access

`draw_count`, `draw_id_at`, and `DrawId::index` expose draw identity. `draw_brush`, `draw_solid_color`, `set_draw_brush`, and `set_draw_color` inspect or update paint. IDs expire when the Canvas is reset.

## Layers

Path and analytic clips use `push_clip_layer`, `push_clip_sdf_rect_layer`, `push_clip_sdf_circle_layer`, `push_clip_sdf_arc_layer`, `push_clip_sdf_line_layer`, `push_clip_sdf_layer`, or `push_clip_sdf_layer_transformed`. Composition uses `push_isolate_layer`, `push_opacity_layer`, `push_blend_layer`, `push_mask_layer`, `push_filter_layer`, and `push_backdrop_layer`. Match each successful push with `pop_layer`. The root canvas is not a closable layer; `pop_layer` returns `None` when no layer is open. `reset` discards open layers and resumes recording at the root.

## Geometry

- Rects: `push_rect`, `push_rect_stroke`, `push_rect_stroke_widths`, `push_rect_shadow`.
- Circles: `push_circle`, `push_circle_stroke`, `push_circle_shadow`.
- Analytic forms: `push_checkerboard`, `push_sdf_arc`, `push_triangle`, `push_arc_shadow`, `push_candlestick`, `push_line`, `push_dash_line`, `push_line_shadow`.
- Kurbo paths: `push_arc`, `push_stroke`, `push_path`.

Most methods accept `impl Into<Brush>`; potentially empty or invalid analytic geometry returns `Option<DrawId>`.
`SdfTriangle::new` requires finite vertices, a finite nonzero `f64` area, and a finite nonnegative
corner radius. A positive area is not discarded by a fixed epsilon. Metal/HLSL scale short-edge
distance and normal arithmetic when squared values overflow or underflow, and derive antialiasing
coverage from the actual transformed gradient length.
`push_checkerboard` records one base rectangle and one alternating-cell `Sdf::Checkerboard`, so
its draw count remains two regardless of area or cell count.

## Images, text, and SVG

`push_image(rect, image, extend, sampling)` embeds a shared image; `push_image_key(rect, key, extend, sampling)` uses the renderer registry. `push_text_layout` records text runs, while `push_text_layout_as_path` records scalable outlines. `push_svg` and `push_svg_with_options` transactionally lower a usvg tree.

## Foreground Gaussian groups

`canvas.push_blur_group(sigma)` blurs the complete child paint until `pop_layer()`. Sigma is in logical pixels and must be finite and nonnegative. Descendant paint determines the input bounds, preserving overflow; use `push_filter_layer` when an explicit SVG filter region is intended. Retained scenes use `RetainedLayerDescriptor::BlurGroup { sigma }`.
