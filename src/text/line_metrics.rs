//! Shared UI line placement over the caller's retained, already-shaped buffer.
use cosmic_text::{Buffer, LayoutLine, LayoutRun};

/// Logical height and baseline offset for one already-shaped visual row.
/// The position is independent of the row's true glyph extents, which remain
/// available for clipping text that overflows the line box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextLinePlacement {
    height: f32,
    baseline: f32,
}

impl TextLinePlacement {
    #[must_use]
    pub fn new(height: f32, baseline: f32) -> Option<Self> {
        (height.is_finite() && height > 0.0 && baseline.is_finite())
            .then_some(Self { height, baseline })
    }
}

/// Iterates visible UI runs with rounded font extents and floored upper half-leading.
///
/// Glyph advances, line tops and fractional line heights stay exact. Empty paragraphs retain
/// their line boxes. Call after shaping; no glyphs are cloned or reshaped here. Positioned
/// canvas/SVG glyphs retain their explicitly authored coordinates.
pub fn text_layout_runs(buffer: &Buffer) -> impl Iterator<Item = LayoutRun<'_>> {
    text_layout_runs_from(buffer, |_| None)
}

/// Places caller-prepared paragraph layouts using the same UI metrics and visibility as buffers.
///
/// `None` uses that paragraph's cached layout; `Some(&[])` omits it. Supplied glyphs must use
/// unchanged source byte indices, shaping directions and font-system-local ids. The view borrows
/// those glyphs without cloning, reshaping or changing the source buffer. Use this for native
/// line-breaking policies rather than making paint and pointer geometry reflow independently.
pub fn text_layout_runs_from<'a>(
    buffer: &'a Buffer,
    mut layouts: impl FnMut(usize) -> Option<&'a [LayoutLine]>,
) -> impl Iterator<Item = LayoutRun<'a>> {
    text_layout_runs_by(buffer, move |paragraph, row| {
        layouts(paragraph)
            .or_else(|| buffer.lines.get(paragraph)?.layout_opt().map(Vec::as_slice))?
            .get(row)
    })
}

/// Places independently borrowed visual rows with the shared UI baseline and visibility rules.
///
/// The resolver receives absolute paragraph and paragraph-local visual-row indices. Return
/// `None` ends that paragraph. Empty lines use an empty `LayoutLine`, not `None`. Rows may borrow
/// a short reflowed prefix and the unchanged source tail without cloning the hidden glyphs.
/// Source clusters, directions and font-system-local ids must remain valid for buffer.
pub fn text_layout_runs_by<'a>(
    buffer: &'a Buffer,
    mut row: impl FnMut(usize, usize) -> Option<&'a LayoutLine>,
) -> impl Iterator<Item = LayoutRun<'a>> {
    text_layout_runs_with_placement(buffer, move |paragraph, visual| {
        row(paragraph, visual).map(|line| (line, None))
    })
}

/// Visit the same borrowed glyph rows with optional caller-prepared vertical placement.
///
/// Inline layout can provide a baseline and a line height independently of shaping.
/// Glyph advances, decorations and ink overflow still come from the original row.
/// Returning no placement for a row applies the shared default baseline policy.
pub fn text_layout_runs_with_placement<'a>(
    buffer: &'a Buffer,
    mut row: impl FnMut(usize, usize) -> Option<(&'a LayoutLine, Option<TextLinePlacement>)>,
) -> impl Iterator<Item = LayoutRun<'a>> {
    let scroll = buffer.scroll();
    let mut paragraph = scroll.line;
    let mut visual_line = 0;
    let mut top = -scroll.vertical;
    let height = buffer.size().1;
    let default_height = buffer.metrics().line_height;
    std::iter::from_fn(move || {
        loop {
            let source = buffer.lines.get(paragraph)?;
            let shape = source.shape_opt()?;
            let current_line = visual_line;
            let resolved = row(paragraph, current_line);
            let Some((line, placement)) = resolved else {
                paragraph += 1;
                visual_line = 0;
                continue;
            };
            visual_line += 1;
            let line_top = top;
            let ascent = line.max_ascent.round();
            let descent = line.max_descent.round();
            let (line_height, baseline) = if let Some(placement) = placement {
                (placement.height, line_top + placement.baseline)
            } else {
                let height = line.line_height_opt.unwrap_or(default_height);
                (
                    height,
                    line_top + ascent + ((height - ascent - descent) * 0.5).floor(),
                )
            };
            top += line_height;
            // Visibility uses the same resolved baseline as painting, including overflow from short
            // line heights. The line box also counts: an empty, partly scrolled paragraph has a caret.
            if height.is_some_and(|height| line_top.min(baseline - ascent) > height) {
                paragraph = buffer.lines.len();
                return None;
            }
            if top.max(baseline + descent) <= 0.0 {
                continue;
            }
            return Some(LayoutRun {
                line_i: paragraph,
                text: source.text(),
                rtl: shape.rtl,
                glyphs: &line.glyphs,
                decorations: &line.decorations,
                line_y: baseline,
                line_top,
                line_height,
                line_w: line.w,
            });
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use cosmic_text::{Attrs, FontSystem, Metrics, Shaping};

    #[test]
    fn custom_row_placement_keeps_original_glyphs_and_advances_the_next_row() {
        let mut fonts = FontSystem::new();
        let mut buffer = Buffer::new(&mut fonts, Metrics::new(14., 28.));
        buffer.set_text("M\nM", &Attrs::new(), Shaping::Advanced, None);
        buffer.shape_until_scroll(&mut fonts, false);
        let default: Vec<_> = text_layout_runs(&buffer).collect();
        assert_eq!(default.len(), 2);
        let rows: Vec<_> = text_layout_runs_with_placement(&buffer, |index, visual| {
            let line = buffer.lines.get(index)?.layout_opt()?.get(visual)?;
            let placement = (index == 0).then(|| TextLinePlacement::new(31., 22.).unwrap());
            Some((line, placement))
        })
        .collect();
        assert_eq!(rows.len(), default.len());
        assert_eq!((rows[0].line_y, rows[0].line_height), (22., 31.));
        assert_eq!(rows[1].line_top, 31.);
        assert_eq!(
            rows[1].line_y - rows[1].line_top,
            default[1].line_y - default[1].line_top
        );
        for (raw, placed) in default.iter().zip(&rows) {
            assert!(!placed.glyphs.is_empty());
            assert!(std::ptr::eq(raw.glyphs, placed.glyphs));
            assert_eq!(placed.line_w, raw.line_w);
        }
        assert!(TextLinePlacement::new(0., 0.).is_none());
        assert!(TextLinePlacement::new(28., f32::NAN).is_none());
    }
}
