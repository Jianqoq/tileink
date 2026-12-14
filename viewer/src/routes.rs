//! Inspector map uses the same baked tiles, inflated discs and A* queries as
//! the fixed-step follower. A second click sets the destination.
use crate::Panel;
use anyhow::Result;
use bevy_reflect::TypePath;
use gfx_ui::{
    build::Widget,
    elements::{CanvasScene, CanvasView},
    input::MouseButton,
    layout::StyleExt,
    lib::peniko::{
        Color,
        kurbo::{Circle, Point, Rect},
    },
    prelude::*,
    var::State,
};
use glam::{Vec2, Vec3Swizzles};
use tileink::{Radius, SdfLineCap};
use tileink_runtime::{
    navigation::{Decision, Disc, Obstacle, TraceLog, WalkSurface},
    studio::Studio,
};

pub fn path() -> &'static str {
    WalkSurface::type_path()
}
#[derive(Default, Clone, Copy)]
pub struct Probe {
    pub start: Option<Vec2>,
    end: Option<Vec2>,
}
impl Panel {
    pub fn bake_route(&self) -> Result<()> {
        let mut s = self.studio.borrow_mut();
        let i = s.selected;
        s.scene.update();
        if let Err(err) = s.bake_navigation(i, WalkSurface::default()) {
            self.status.set(err.to_string());
            return Ok(());
        }
        if !s.scene.components(i).contains_key(path()) {
            s.add_component(path())?;
        }
        drop(s);
        self.land.brush.set(None);
        self.probe.set(Probe::default());
        self.component.set(Some(path()));
        self.tab.set(3);
        self.update_title();
        self.inspector_tabs()?;
        self.publish();
        self.inspect()
    }
    pub fn nav_fields(&self, s: &Studio) -> Result<()> {
        let i = s.selected;
        let Some(&params) = s.scene.world().get::<WalkSurface>(s.scene.entity(i)) else {
            return Ok(());
        };
        self.group("Navigation mesh")?;
        for (name, key, v) in [
            ("Slope (°)", "/slope", params.slope),
            ("Clearance", "/clearance", params.clearance),
        ] {
            self.field(name.into(), v.to_string(), move |p, text| {
                p.apply_field(path(), key, serde_json::json!(text.trim().parse::<f32>()?))
            })?;
        }
        let mesh = match s.bake_navigation(i, params) {
            Ok(m) => m,
            Err(e) => {
                self.caption(&self.inspector, State::new(e.to_string()))?;
                return self.remove_component(path());
            }
        };
        let origin = mesh.origin.xz();
        let span = mesh.terrain.span();
        let uv = |p: Vec2| (p - origin) / span + Vec2::splat(0.5);
        let discs = (0..s.scene.len())
            .filter(|&j| s.scene.parent(j).is_none())
            .filter_map(|j| {
                let b = s.scene.world().get::<Obstacle>(s.scene.entity(j))?;
                Some(Disc {
                    center: s.scene.global(j).w_axis.truncate().xz(),
                    radius: b.radius,
                })
            })
            .collect::<Vec<_>>();
        let probe = self.probe.get();
        let route = probe
            .start
            .zip(probe.end)
            .and_then(|(a, b)| mesh.path(a, b, &discs));
        let label = match (probe.start, probe.end, &route) {
            (None, _, _) => "Pick start".into(),
            (_, None, _) => "Pick destination".into(),
            (_, _, Some(line)) => format!(
                "{:.1} m  ·  {} points",
                line.windows(2).map(|p| p[0].distance(p[1])).sum::<f32>(),
                line.len()
            ),
            _ => "No route".into(),
        };
        let boxes = mesh
            .patches()
            .map(|p| (uv(p[0].xz()), uv(p[2].xz())))
            .collect::<Vec<_>>();
        self.caption(
            &self.inspector,
            State::new(format!("{} faces    /    {label}", boxes.len() * 2)),
        )?;
        let p = self.clone();
        self.inspector
            .push_with::<CanvasView, _>(move |view, ctx| {
                view.height(px(248.))
                    .flex_shrink(0.)
                    .automation_id("Route map")
                    .scene(CanvasScene::new(move |c, m| {
                        let off = (m.width - 240.) * 0.5;
                        let point = |p: Vec2| {
                            Point::new((off + p.x * 240.) as f64, (4. + p.y * 240.) as f64)
                        };
                        let project = |p: Vec2| point((p - origin) / span + Vec2::splat(0.5));
                        c.push_rect(
                            Rect::new(0., 0., m.width as f64, m.height as f64),
                            Radius::all(5.),
                            Color::from_rgb8(21, 25, 31),
                        );
                        for &(a, b) in &boxes {
                            let p = point(a);
                            let q = point(b);
                            c.push_rect(
                                Rect::new(p.x, p.y, q.x, q.y),
                                Radius::all(0.),
                                Color::from_rgb8(47, 93, 95),
                            );
                        }
                        for d in &discs {
                            let uv = (d.center - origin) / span + Vec2::splat(0.5);
                            if uv.min_element() >= 0. && uv.max_element() <= 1. {
                                c.push_circle(
                                    Circle::new(point(uv), (d.radius / span * 240.) as f64),
                                    Color::from_rgb8(224, 121, 107),
                                );
                            }
                        }
                        if let Some(way) = &route {
                            let pts = way.iter().copied().map(project).collect::<Vec<_>>();
                            c.push_polyline(
                                &pts,
                                2.4,
                                SdfLineCap::Round,
                                Color::from_rgb8(154, 240, 224),
                            );
                        }
                        for pos in [probe.start, probe.end].into_iter().flatten() {
                            c.push_circle(
                                Circle::new(project(pos), 4.),
                                Color::from_rgb8(255, 207, 111),
                            );
                        }
                        Ok(())
                    }));
                view.on_clicked(ctx, MouseButton::Left, move |e| {
                    if let Some((x, y)) = e.global_pos(e.event.id) {
                        let d = Vec2::new(
                            e.event.x - x - e.size(e.event.id)?.0 * 0.5,
                            e.event.y - y - 124.,
                        );
                        if d.abs().max_element() <= 120. {
                            let at = origin + d * span / 240.;
                            p.probe
                                .set(if probe.start.is_none() || probe.end.is_some() {
                                    Probe {
                                        start: Some(at),
                                        end: None,
                                    }
                                } else {
                                    Probe {
                                        end: Some(at),
                                        ..probe
                                    }
                                });
                            p.inspect()?;
                        }
                    }
                    Ok(())
                });
                Ok(())
            })?;
        self.button(&self.inspector, "Clear route", false, |p| {
            p.probe.set(Default::default());
            p.inspect()
        })?;
        self.remove_component(path())
    }
}
pub fn trace(world: &bevy_ecs::world::World, index: usize) -> Option<String> {
    let log = world.get_resource::<TraceLog>()?;
    let (e, trace) = log.0.iter().nth(index.checked_rem(log.0.len())?)?;
    world.get_entity(*e).ok()?;
    let label = world
        .get::<bevy_ecs::name::Name>(*e)
        .map_or("Agent", |n| n.as_str());
    let path = trace
        .nodes
        .iter()
        .map(|n| {
            format!(
                "{} {}",
                n.name,
                match n.result {
                    Decision::Success => "✓",
                    Decision::Failure => "×",
                    Decision::Running => "…",
                }
            )
        })
        .collect::<Vec<_>>()
        .join("  ›  ");
    let count = trace.path.len();
    let unit = if count == 1 { "point" } else { "points" };
    Some(format!("{label}    {path}    /    {count} {unit}"))
}

#[test]
fn trace_handles_one_waypoint_and_a_despawned_agent() {
    let mut world = bevy_ecs::world::World::new();
    let id = world.spawn(bevy_ecs::name::Name::new("Pilot")).id();
    let mut log = TraceLog::default();
    log.0.entry(id).or_default().path.push(Vec2::ZERO);
    world.insert_resource(log);
    assert!(trace(&world, 0).unwrap().ends_with("1 point"));
    world.despawn(id);
    assert!(trace(&world, 0).is_none());
}
