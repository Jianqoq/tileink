//! Canvas overlays use logical pixels, independent of viewport AA and render scale.
use gfx_ui::lib::peniko::{
    Color,
    kurbo::{Circle, Point, Rect},
};
use glam::{Vec2, Vec3};
use tileink::{Canvas, Radius, SdfLineCap};
use tileink_runtime::{
    editor::gizmo::{Gizmo, Projection, Tool},
    studio::Studio,
};

fn point(p: Vec2) -> Point {
    Point::new(p.x as f64, p.y as f64)
}
fn axis(j: usize) -> Color {
    let [r, g, b] = [[247, 98, 104], [121, 224, 138], [97, 162, 255]][j];
    Color::from_rgb8(r, g, b)
}
fn line(c: &mut Canvas, a: Vec2, b: Vec2, w: f32, color: Color) {
    c.push_polyline(&[point(a), point(b)], w, SdfLineCap::Round, color);
}
pub fn brush(c: &mut Canvas, s: &Studio, size: Vec2, land: &crate::terrain::Tools) {
    let Some(t) = s.terrain(s.selected) else {
        return;
    };
    let m = s.scene.global(s.selected);
    let p = Projection::new(s, size);
    let project = |at: Vec2| p.project(m.transform_point3(Vec3::new(at.x, t.elevation(at)?, at.y)));
    let stroke = land.stroke.borrow();
    let Some(&center) = stroke.last() else { return };
    let ink = Color::from_rgba8(167, 255, 243, 223);
    for pair in stroke.windows(2) {
        if let (Some(a), Some(b)) = (project(pair[0]), project(pair[1])) {
            line(c, a, b, 2., ink);
        }
    }
    let edge = |i: f32| {
        project(center + Vec2::from_angle(i * std::f32::consts::TAU / 48.) * land.radius.get())
    };
    for k in 0..48 {
        if let (Some(a), Some(b)) = (edge(k as f32), edge(k as f32 + 1.)) {
            line(c, a, b, 1.5, ink);
        }
    }
}
pub fn backdrop(c: &mut Canvas, s: &Studio, size: Vec2, grid: bool) {
    tileink_runtime::backdrop(c, size.x.into(), size.y.into());
    if !grid {
        return;
    }
    let p = Projection::new(s, size);
    let step = s.camera.radius * 0.16;
    let center = Vec3::new(0., s.grid_floor(), 0.);
    let origin = center
        + Vec3::new(
            (s.camera.center.x / step).round(),
            0.,
            (s.camera.center.z / step).round(),
        ) * step;
    for (u, v) in [(Vec3::X, Vec3::Z), (Vec3::Z, Vec3::X)] {
        for index in -22i32..=22 {
            let pos = origin + u * (index as f32 * step);
            let mut a = pos - 22. * step * v;
            let mut b = pos + 22. * step * v;
            // Clip at a positive eye depth before the perspective divide.
            let depth = |x| -p.view.transform_point3(x).z;
            let min = step * 2.;
            if depth(a) < min && depth(b) < min {
                continue;
            }
            if depth(a) < min {
                a = a.lerp(b, (min - depth(a)) / (depth(b) - depth(a)));
            }
            if depth(b) < min {
                b = b.lerp(a, (min - depth(b)) / (depth(a) - depth(b)));
            }
            if let (Some(a), Some(b)) = (p.project(a), p.project(b)) {
                let major = (pos.dot(u) / step).round() as i32 % 5 == 0;
                line(
                    c,
                    a,
                    b,
                    if major { 1. } else { 0.8 },
                    Color::from_rgba8(184, 197, 213, if major { 42 } else { 21 }),
                );
            }
        }
    }
}
pub fn overlay(
    c: &mut Canvas,
    s: &Studio,
    size: Vec2,
    tool: Tool,
    selected: Option<usize>,
    compass: bool,
    preview: bool,
) {
    if compass {
        let origin = Vec2::new(size.x - 53., 54.);
        let camera = s.camera.view(Vec3::Y).camera;
        c.push_circle(
            Circle::new(point(origin), 37.),
            Color::from_rgba8(18, 21, 27, 96),
        );
        let mut axes = [0, 1, 2].map(|j| {
            let d = camera.transform_vector3([Vec3::X, Vec3::Y, Vec3::Z][j]);
            (d.z, Vec2::new(d.x, -d.y) * 28., j)
        });
        axes.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, d, j) in axes {
            line(
                c,
                origin - d,
                origin,
                1.4,
                Color::from_rgba8(154, 170, 196, 124),
            );
            line(c, origin, origin + d, 2., axis(j));
            c.push_circle(Circle::new(point(origin + d), 4.5), axis(j));
        }
    }
    if preview || s.ui_selected() {
        return;
    }
    let Some(g) = Gizmo::new(s, tool, size) else {
        return;
    };
    let ink = Color::from_rgba8(12, 15, 20, 180);
    for (j, curve) in g.curves.iter().enumerate() {
        let Some(&end) = curve.last() else {
            continue;
        };
        let color = if selected == Some(j) {
            Color::from_rgb8(255, 214, 93)
        } else {
            axis(j)
        };
        let points = curve.iter().copied().map(point).collect::<Vec<_>>();
        c.push_polyline(&points, 4.4, SdfLineCap::Round, ink);
        c.push_polyline(&points, 2.5, SdfLineCap::Round, color);
        if tool == Tool::Scale {
            c.push_rect(
                Rect::from_center_size(point(end), (11., 11.)),
                Radius::all(1.5),
                color,
            );
        } else if tool == Tool::Move {
            let direction = (end - g.center).normalize();
            for step in 0..12 {
                let side = direction.perp() * (0.5 + step as f32 * 0.4);
                let base = end - direction * step as f32;
                line(c, base - side, base + side, 1.6, color);
            }
        }
    }
    c.push_circle(Circle::new(point(g.center), 6.), ink);
    c.push_circle(
        Circle::new(point(g.center), 3.5),
        Color::from_rgb8(241, 244, 248),
    );
}
