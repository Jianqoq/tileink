use super::*;
use crate::shared::layer::filter::{blur_extent, filter_outset, region_rect};

impl Canvas {
    /// Returns the bounds of recorded paint in logical canvas coordinates.
    ///
    /// This on-demand query walks the command tree, including appended children, and
    /// preserves fractional edges for rectangles, flattened paths, and effect regions.
    /// It uses conservative raster bounds for primitives whose precise ink is unavailable,
    /// such as bitmap glyphs. It accounts for rectangular bounds of clips and masks, but
    /// does not resolve holes or occlusion. Paint outside the surface is included because a
    /// canvas can be placed in another canvas without adding a clip.
    ///
    /// Empty output returns `None`. This is geometry for composition, not an antialias
    /// fringe or damage query. Hit-test coverage belongs to the caller.
    #[must_use]
    pub fn recorded_paint_bounds(&self) -> Option<Rect> {
        let bounds = self.recorded_bounds_of_list(ROOT_COMMAND_LIST_ID)?;
        let scale = self.scale_f64();
        // Divide the edges directly. Multiplying by an approximate reciprocal can
        // turn an integer layout edge into the previous pixel when callers floor it.
        Some(Rect::new(
            bounds.x0 / scale,
            bounds.y0 / scale,
            bounds.x1 / scale,
            bounds.y1 / scale,
        ))
    }

    fn recorded_bounds_of_list(&self, list: CommandListId) -> Option<Rect> {
        self.command_lists[list]
            .commands
            .iter()
            .filter_map(|command| match command {
                Command::Draw(index) => {
                    let draw = &self.draw_records[*index];
                    if self.brush_can_paint(draw) {
                        self.recorded_draw_bounds(draw)
                    } else {
                        None
                    }
                }
                Command::MaterializedRetainedScene { fragment, .. } => {
                    self.recorded_bounds_of_list(fragment.start)
                }
                Command::Layer {
                    layer, children, ..
                } => self.recorded_layer_bounds(layer, *children),
                Command::MaskLayer {
                    layer,
                    content,
                    mask,
                    ..
                } => nonempty_rect(
                    self.recorded_bounds_of_list(*content)?
                        .intersect(self.recorded_bounds_of_list(*mask)?)
                        .intersect(region_rect(&layer.region)),
                ),
            })
            .reduce(|bounds, rect| bounds.union(rect))
    }

    fn recorded_layer_bounds(&self, layer: &Layer, children: CommandListId) -> Option<Rect> {
        match layer {
            Layer::Opacity { opacity, .. }
            | Layer::Backdrop {
                opacity: Some(opacity),
                ..
            } if *opacity == 0. => None,
            // Filters with sources such as Flood can paint without any recorded descendants.
            Layer::Filter {
                filter,
                sample_region,
            } => filter_region_rect(filter, sample_region),
            Layer::Backdrop {
                filter,
                sample_region,
                ..
            } => {
                match (
                    self.recorded_bounds_of_list(children),
                    filter_region_rect(filter, sample_region),
                ) {
                    (Some(child), Some(backdrop)) => Some(child.union(backdrop)),
                    (bounds, None) | (None, bounds) => bounds,
                }
            }
            // A compositing mode can modify destination pixels even where its source is
            // transparent. Keep the clip as a conservative bound for such groups.
            Layer::Blend { draw, .. } => self.recorded_draw_bounds(&self.draw_records[*draw]),
            Layer::BlurGroup { sigma } => {
                let extent = f64::from(blur_extent(*sigma));
                Some(
                    self.recorded_bounds_of_list(children)?
                        .inflate(extent, extent),
                )
            }
            _ => {
                let content = self.recorded_bounds_of_list(children)?;
                if let Some(draw) = layer.hidden_draw() {
                    nonempty_rect(
                        content.intersect(self.recorded_draw_bounds(&self.draw_records[draw])?),
                    )
                } else {
                    Some(content)
                }
            }
        }
    }

    fn brush_can_paint(&self, draw: &DrawRecord) -> bool {
        if draw.brush_offset == DrawRecord::NONE {
            return false;
        }
        let offset = draw.brush_offset as usize;
        !crate::shared::brush::encoded_brush_is_transparent(&self.brush_blob[offset..])
    }

    fn recorded_draw_bounds(&self, draw: &DrawRecord) -> Option<Rect> {
        let local = match self.draw_sdf(draw) {
            Some(Sdf::Rect(rect)) => Some(rect.geometry_rect()),
            Some(Sdf::RectStroke(stroke)) => Some(stroke.outer_rect().geometry_rect()),
            _ => match self.draw_sdf_shadow(draw) {
                Some(SdfShadow::Rect(shadow)) => Some(shadow.geometry_rect()),
                _ => None,
            },
        };
        if let Some(local) = local {
            let transform = draw.transform;
            let affine = Affine::new(
                [
                    transform.a,
                    transform.b,
                    transform.c,
                    transform.d,
                    transform.e,
                    transform.f,
                ]
                .map(f64::from),
            );
            return nonempty_rect(affine.transform_rect_bbox(local));
        }

        if let Some(path_id) = draw.path_id() {
            let path = &self.path_records[path_id as usize];
            let start = path.line_start as usize;
            let end = start + path.line_count as usize;
            let bounds = self.lines[start..end]
                .iter()
                .map(|line| {
                    let [start, end] = [line.p0, line.p1].map(|[x, y]| {
                        let (x, y) = path.transform.transform_point(x, y);
                        Point::new(f64::from(x), f64::from(y))
                    });
                    Rect::from_points(start, end)
                })
                .reduce(|bounds, line| bounds.union(line))?;
            return nonempty_rect(bounds);
        }

        let PixelBounds { x0, y0, x1, y1 } = draw.pixel_bounds;
        nonempty_rect(Rect::new(
            f64::from(x0),
            f64::from(y0),
            f64::from(x1),
            f64::from(y1),
        ))
    }
}

fn nonempty_rect(rect: Rect) -> Option<Rect> {
    (rect.is_finite() && rect.width() > 0. && rect.height() > 0.).then_some(rect)
}

fn filter_region_rect(filter: &Filter, region: &Region) -> Option<Rect> {
    let bounds = nonempty_rect(region_rect(region))?;
    let outset = f64::from(filter_outset(filter));
    Some(bounds.inflate(outset, outset))
}
