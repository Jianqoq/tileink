use crate::panel::Panel;
use anyhow::Result;
use gfx_ui::{
    build::Widget,
    elements::{CanvasScene, CanvasView},
    input::MouseButton,
    layout::StyleExt,
    lib::peniko::{
        Color,
        kurbo::{Point, Rect},
    },
    prelude::*,
};
use tileink::{Radius, SdfLineCap};
use tileink_runtime::timeline::Track;

fn seek(x: f32, width: f32, duration: f32, keys: &[f32]) -> f32 {
    let span = (width - 24.).max(1.);
    let x = (x - 12.).clamp(0., span);
    let distance = |v: f32| (span * v / duration - x).abs();
    keys.iter()
        .copied()
        .min_by(|a, b| distance(*a).total_cmp(&distance(*b)))
        .filter(|v| distance(*v) <= 6.)
        .unwrap_or_else(|| ((duration * x / span * 1000.).round() / 1000.).min(duration))
}
impl Panel {
    pub(super) fn ruler(&self, index: usize, track: &Track, time: f32) -> Result<()> {
        let p = self.clone();
        let duration = track.duration;
        let markers: Vec<_> = track.markers.iter().map(|m| m.time).collect();
        let marks: Vec<_> = track.keys.iter().map(|k| k.time).collect();
        self.inspector
            .push_with::<CanvasView, _>(move |view, ctx| {
                let c = p.theme.tokens.get_val().primary;
                let accent = Color::from_rgb8(c.r, c.g, c.b);
                let steps = marks.clone();
                view.height(px(62.))
                    .flex_shrink(0.)
                    .automation_id("Keyframe ruler")
                    .scene(CanvasScene::new(move |canvas, m| {
                        let w = m.width as f64;
                        let at = |fraction: f32| 12. + (w - 24.).max(1.) * f64::from(fraction);
                        canvas.push_rect(
                            Rect::new(0., 0., w, 62.),
                            Radius::all(5.),
                            Color::from_rgb8(22, 26, 32),
                        );
                        let rail = Color::from_rgb8(80, 88, 101);
                        let draw =
                            |canvas: &mut tileink::Canvas, x: f64, top: f64, low: f64, color| {
                                canvas.push_polyline(
                                    &[Point::new(x, top), Point::new(x, low)],
                                    1.2,
                                    SdfLineCap::Butt,
                                    color,
                                )
                            };
                        for i in 0..=20 {
                            draw(
                                canvas,
                                at(i as f32 / 20.),
                                7.,
                                if i % 5 == 0 { 19. } else { 12. },
                                rail,
                            );
                        }
                        canvas.push_rect(Rect::new(12., 38., at(1.), 40.), Radius::all(1.), rail);
                        for &time in &markers {
                            let x = at(time / duration);
                            canvas.push_rect(
                                Rect::new(x - 2.5, 21., x + 2.5, 28.),
                                Radius::all(1.),
                                Color::from_rgb8(196, 150, 248),
                            );
                        }
                        let x = at(time / duration);
                        draw(canvas, x, 5., 56., accent);
                        canvas.push_rect(
                            Rect::new(x - 4., 4., x + 4., 12.),
                            Radius::all(2.),
                            accent,
                        );
                        for key in &steps {
                            let x = at(*key / duration);
                            let ink = if *key == time {
                                accent
                            } else {
                                Color::from_rgb8(240, 194, 103)
                            };
                            let points = [(0., -6.), (6., 0.), (0., 6.), (-6., 0.), (0., -6.)]
                                .map(|(dx, dy)| Point::new(x + dx, 39. + dy));
                            canvas.push_polyline(&points, 3., SdfLineCap::Round, ink);
                        }
                        Ok(())
                    }));
                let click = p.clone();
                let keys = marks.clone();
                view.on_clicked(ctx, MouseButton::Left, move |e| {
                    if let Some((x, _)) = e.global_pos(e.event.id) {
                        click.seek_key(
                            index,
                            seek(e.event.x - x, e.size(e.event.id)?.0, duration, &keys),
                        )?;
                    }
                    Ok(())
                });
                let drag = p.clone();
                let keys = marks.clone();
                view.on_drag(ctx, move |e| {
                    if let Some((x, _)) = e.global_pos(e.event.id) {
                        drag.preview_key(
                            index,
                            seek(e.event.x - x, e.size(e.event.id)?.0, duration, &keys),
                        )?;
                    }
                    Ok(())
                });
                view.on_drag_ended(ctx, move |e| {
                    if e.event.cancelled {
                        p.seek_key(index, time)?;
                    } else if let Some((x, _)) = e.global_pos(e.event.id) {
                        p.seek_key(
                            index,
                            seek(e.event.x - x, e.size(e.event.id)?.0, duration, &marks),
                        )?;
                    }
                    Ok(())
                });
                Ok(())
            })?;
        Ok(())
    }
}
#[test]
fn nearest_marker_wins_and_scrubbing_clamps_to_timeline() {
    let marks = [0.25, 0.32, 0.8];
    assert_eq!(seek(42., 124., 1., &marks), 0.32);
    assert_eq!(seek(-35., 124., 1., &marks), 0.);
    assert_eq!(seek(800., 124., 1., &marks), 1.);
    assert_eq!(seek(62., 124., 1., &marks), 0.5);
}
