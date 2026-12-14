//! Edit four normalized-age control points. Both the curve and the scene
//! use linear interpolation. Releasing the pointer commits one history item.
use super::*;
use gfx_ui::elements::{CanvasScene, CanvasView};
use gfx_ui::lib::peniko::{
    Color,
    kurbo::{Circle, Point, Rect as Bounds},
};
use serde_json::json;
use tileink::{Radius, SdfLineCap};
use tileink_runtime::bevy_tileink::ParticleEmitter;
pub(crate) fn path() -> &'static str {
    <ParticleEmitter as bevy_reflect::TypePath>::type_path()
}
fn edit(y: f32, x: f32, width: f32, limit: f32) -> (usize, f32) {
    (
        (((x - 10.) / (width - 20.).max(1.) * 3.).round() as usize).min(3),
        ((54. - y) / 46.).clamp(0., 1.) * limit,
    )
}
impl Panel {
    pub(super) fn emitter_fields(&self, s: &Studio) -> Result<()> {
        let e = *s
            .scene
            .world()
            .get::<ParticleEmitter>(s.scene.entity(s.selected))
            .context("missing emitter")?;
        self.group("GPU particles")?;
        self.flag("Emit".into(), e.enabled, |p, v| {
            p.apply_field(path(), "/enabled", json!(v))
        })?;
        self.linear_picker(
            crate::interface::colors::Ink::Particle,
            [e.color[0], e.color[1], e.color[2], 1.],
        )?;
        self.vector_fields("Launch", e.velocity, |p, v, _| {
            p.apply_field(path(), "/velocity", json!(v))
        })?;
        for (title, field, n) in [("Particles", "/count", e.count), ("Seed", "/seed", e.seed)] {
            self.field(title.into(), n.to_string(), move |p, v| {
                p.apply_field(path(), field, json!(v.trim().parse::<u32>()?))
            })?;
        }
        for (title, field, n) in [
            ("Lifetime (s)", "/lifetime", e.lifetime),
            ("Preview (s)", "/seconds", e.seconds),
            ("Spread", "/spread", e.spread),
            ("Gravity", "/gravity", e.gravity),
            ("Trail (s)", "/trail", e.trail),
        ] {
            self.field(title.into(), n.to_string(), move |p, v| {
                p.apply_field(path(), field, json!(v.trim().parse::<f32>()?))
            })?;
        }
        self.curve(
            "Radius curve",
            "/radius",
            e.radius,
            e.radius.into_iter().fold(0.2, f32::max),
        )?;
        self.curve("Opacity curve", "/opacity", e.opacity, 1.)?;
        self.remove_component(path())
    }
    fn curve(
        &self,
        title: &'static str,
        key: &'static str,
        values: [f32; 4],
        limit: f32,
    ) -> Result<()> {
        self.group(title)?;
        let p = self.clone();
        self.inspector
            .push_with::<CanvasView, _>(move |view, ctx| {
                let ink = p.theme.tokens.get_val().primary;
                let color = Color::from_rgb8(ink.r, ink.g, ink.b);
                view.height(px(62.))
                    .flex_shrink(0.)
                    .automation_id(title)
                    .scene(CanvasScene::new(move |c, m| {
                        let width = m.width as f64;
                        c.push_rect(
                            Bounds::new(0., 0., width, 62.),
                            Radius::all(6.),
                            Color::from_rgb8(21, 25, 31),
                        );
                        let points: [Point; 4] = std::array::from_fn(|i| {
                            Point::new(
                                10. + (width - 20.) * i as f64 / 3.,
                                54. - 46. * f64::from(values[i] / limit),
                            )
                        });
                        for p in points {
                            c.push_polyline(
                                &[Point::new(p.x, 8.), Point::new(p.x, 54.)],
                                1.,
                                SdfLineCap::Butt,
                                Color::from_rgb8(53, 61, 72),
                            );
                        }
                        c.push_polyline(&points, 1.8, SdfLineCap::Round, color);
                        for p in points {
                            c.push_circle(Circle::new(p, 3.8), color);
                        }
                        Ok(())
                    }));
                let set = move |x, y, w| {
                    let (i, v) = edit(y, x, w, limit);
                    let mut changed = values;
                    changed[i] = v;
                    p.apply_field(path(), key, json!(changed))
                };
                let click = set.clone();
                view.on_clicked(ctx, gfx_ui::input::MouseButton::Left, move |e| {
                    if let Some((x, y)) = e.global_pos(e.event.id) {
                        click(e.event.x - x, e.event.y - y, e.size(e.event.id)?.0)?;
                    }
                    Ok(())
                });
                view.on_drag_ended(ctx, move |e| {
                    if !e.event.cancelled
                        && let Some((x, y)) = e.global_pos(e.event.id)
                    {
                        set(
                            e.event.x - e.event.total_dx - x,
                            e.event.y - y,
                            e.size(e.event.id)?.0,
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
fn curves_snap_to_nearest_handle_and_clamp_values() {
    assert_eq!(edit(70., -3., 200., 0.2), (0, 0.));
    assert_eq!(edit(-10., 160., 160., 0.2), (3, 0.2));
    assert_eq!(edit(31., 70., 200., 1.), (1, 0.5));
}
