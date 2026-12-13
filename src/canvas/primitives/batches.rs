//! Same-brush draws share immutable paint storage. Individual draw edits append
//! replacement paint, so they cannot change their neighbours.
use super::*;
use crate::{SdfLineCap, shared::gpu_sdf::ENCODED_SDF_WORDS};

/// Contiguous handles in painter order, valid until the recording canvas is reset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DrawBatch {
    first: DrawId,
    len: usize,
}

impl DrawBatch {
    #[must_use]
    pub const fn len(self) -> usize {
        self.len
    }

    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.len == 0
    }

    /// Empty line segments are omitted, so the index refers to emitted draws.
    #[must_use]
    pub fn get(self, index: usize) -> Option<DrawId> {
        (index < self.len).then(|| DrawId {
            index: self.first.index + index as u32,
            ..self.first
        })
    }
}

impl Canvas {
    /// Record filled rectangles with a common radius and paint.
    pub fn push_rects(
        &mut self,
        rects: &[Rect],
        radius: Radius,
        brush: impl Into<Brush>,
    ) -> DrawBatch {
        self.batch_sdfs(
            rects.iter().map(|r| {
                Sdf::Rect(SdfRect {
                    start: Point::new(r.x0, r.y0),
                    end: Point::new(r.x1, r.y1),
                    radius,
                })
            }),
            brush.into(),
        )
    }

    /// Record filled circles with common paint.
    pub fn push_circles(&mut self, circles: &[Circle], brush: impl Into<Brush>) -> DrawBatch {
        self.batch_sdfs(
            circles.iter().map(|c| {
                Sdf::Circle(SdfCircle {
                    center: c.center,
                    radius: c.radius as f32,
                })
            }),
            brush.into(),
        )
    }

    /// Record independent segments, omitting empty lines just like [`Canvas::push_line`].
    pub fn push_lines(&mut self, lines: &[SdfLine], brush: impl Into<Brush>) -> DrawBatch {
        self.batch_lines(lines.iter().copied(), brush.into())
    }

    /// Draw consecutive point pairs as independent segments. Caps and translucent
    /// overlap apply per segment. Use a stroked path for joined outlines.
    pub fn push_polyline(
        &mut self,
        points: &[Point],
        width: f32,
        cap: SdfLineCap,
        brush: impl Into<Brush>,
    ) -> DrawBatch {
        if !width.is_finite() || width <= 0.0 {
            return self.batch_sdfs(std::iter::empty(), brush.into());
        }
        self.batch_lines(
            points
                .windows(2)
                .map(|pair| SdfLine::new(pair[0], pair[1], width, cap)),
            brush.into(),
        )
    }

    /// Record candles in the supplied order.
    ///
    /// # Panics
    /// Panics if any body or wick width is invalid.
    pub fn push_candlesticks(
        &mut self,
        candles: &[SdfCandleStick],
        brush: impl Into<Brush>,
    ) -> DrawBatch {
        for candle in candles {
            candle.validate_widths();
        }
        self.batch_sdfs(candles.iter().copied().map(Sdf::CandleStick), brush.into())
    }

    fn batch_lines(&mut self, lines: impl Iterator<Item = SdfLine>, brush: Brush) -> DrawBatch {
        self.batch_sdfs(lines.filter(|line| !line.is_empty()).map(Sdf::Line), brush)
    }

    fn batch_sdfs(&mut self, mut shapes: impl Iterator<Item = Sdf>, brush: Brush) -> DrawBatch {
        let start = self.draw_count();
        let first = DrawId {
            index: start as u32,
            generation: self.draw_generation,
        };
        let Some(head) = shapes.next() else {
            return DrawBatch { first, len: 0 };
        };
        let (min, max) = shapes.size_hint();
        let count = 1 + max.unwrap_or(min);
        self.draw_records.reserve(count);
        self.sdf_blob.reserve(count * ENCODED_SDF_WORDS);
        self.current_command_list_mut().commands.reserve(count);
        let encoded = self.push_brush(brush);
        for sdf in std::iter::once(head).chain(shapes) {
            self.record_sdf_with_brush(self.physical_sdf(sdf), encoded, DrawTag::Brush, true);
        }
        DrawBatch {
            first,
            len: self.draw_count() - start,
        }
    }
}

#[cfg(test)]
mod tests;
