//! Shared box geometry and face artwork for both directions of texture exchange.
use peniko::{
    Color,
    kurbo::{Affine, Circle, Point, Rect},
};
use std::rc::Rc;
use tileink::{scene3d::*, *};

#[path = "device.rs"]
mod device;
pub use device::{DemoResult, context};

pub fn cube(ctx: &NativeContext) -> DemoResult<Mesh> {
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    for (normal, up) in [
        (Vec3::Z, Vec3::Y),
        (-Vec3::Z, Vec3::Y),
        (Vec3::X, Vec3::Y),
        (-Vec3::X, Vec3::Y),
        (Vec3::Y, -Vec3::Z),
        (-Vec3::Y, Vec3::Z),
    ] {
        let right = up.cross(normal);
        let base = vertices.len() as u32;
        for [u, v] in [[0., 0.], [1., 0.], [1., 1.], [0., 1.]] {
            let position = normal + right * (2. * u - 1.) + up * (1. - 2. * v);
            vertices.push(Vertex {
                position: position.to_array(),
                normal: normal.to_array(),
                uv: [u, v],
            });
        }
        indices.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    Ok(Mesh::new(ctx, &vertices, &indices)?)
}

pub fn instrument() -> DemoResult<RetainedScene> {
    let mut c = Canvas::new(384, 384, 1.);
    c.push_rect(
        Rect::new(0., 0., 384., 384.),
        Radius::ZERO,
        Color::from_rgb8(86, 122, 144),
    );
    c.push_rect(
        Rect::new(4., 4., 380., 380.),
        Radius::all(28.),
        Color::from_rgb8(24, 48, 69),
    );
    let center = Point::new(192., 192.);
    c.push_circle(Circle::new(center, 163.), Color::from_rgb8(10, 27, 45));
    for i in 0..64 {
        let angle = (f64::from(i) / 63. * 1.5 - 1.25) * std::f64::consts::PI;
        let point = Point::new(192. + 134. * angle.cos(), 192. + 134. * angle.sin());
        let color = if i < 44 {
            Color::from_rgb8(72, 240, 210)
        } else {
            Color::from_rgb8(54, 82, 101)
        };
        c.push_circle(Circle::new(point, if i % 4 == 0 { 5. } else { 3. }), color);
    }
    for (i, h) in [48., 75., 112., 88., 132., 60., 93.]
        .into_iter()
        .enumerate()
    {
        let x = 122. + i as f64 * 21.;
        c.push_rect(
            Rect::new(x, 239. - h, x + 13., 239.),
            Radius::all(6.),
            Color::from_rgb8(249, 200, 95),
        );
    }
    c.push_rect(
        Rect::new(158., 288., 226., 299.),
        Radius::all(5.),
        Color::from_rgb8(198, 220, 239),
    );
    let root = RetainedNodeId::for_owner(1);
    let mut scene = RetainedScene::new(384, 384, 1., root)?;
    scene
        .transaction()
        .insert_scene(
            RetainedParent::content(root),
            None,
            RetainedNodeId::for_owner(2),
            Rc::new(c),
            Affine::IDENTITY,
        )
        .commit()?;
    Ok(scene)
}

pub fn draw<'a>(mesh: &'a Mesh, albedo: &'a NativeTexture, angle: f32) -> Instance<'a> {
    Instance {
        mesh,
        albedo,
        model: Mat4::from_rotation_x(0.38)
            * Mat4::from_rotation_y(angle)
            * Mat4::from_scale(Vec3::splat(0.62)),
        tint: [1.; 4],
    }
}

pub fn camera() -> View {
    View {
        light: Vec3::new(-0.28, 0.5, 1.),
        ..View::default()
    }
}
