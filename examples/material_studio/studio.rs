use super::device::{DemoResult, context};
use peniko::Color;
use std::f32::consts::PI;
use tileink::{scene3d::*, *};

const SIZE: [u32; 2] = [1152, 672];

#[path = "../common/sphere.rs"]
mod geometry;

// A curved sweep keeps the floor and background continuous.
fn sweep(ctx: &NativeContext) -> DemoResult<Mesh> {
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    let arc = (0..=32).map(|i| {
        let (s, c) = (i as f32 * PI / 64.).sin_cos();
        (2. * (1. - c), -2. - 2. * s, c, s)
    });
    for (y, z, ny, nz) in std::iter::once((0., 8., 1., 0.))
        .chain(arc)
        .chain([(12., -4., 0., 1.)])
    {
        let i = vertices.len() as u32;
        for x in [-12., 12.] {
            vertices.push(Vertex {
                position: [x, y, z],
                normal: [0., ny, nz],
                uv: [0., 0.],
            });
        }
        if i > 0 {
            indices.extend_from_slice(&[i - 2, i - 1, i, i + 1, i, i - 1]);
        }
    }
    Ok(Mesh::new(ctx, &vertices, &indices)?)
}

fn white(ctx: &NativeContext) -> DemoResult<NativeTexture> {
    let white = ctx.create_texture(1, 1)?;
    let mut renderer = NativeRenderer::with_context(ctx, 1, 1)?;
    renderer.set_clear_color(Color::WHITE);
    renderer
        .render_to_texture(&Canvas::new(1, 1, 1.), &white)?
        .wait()?;
    Ok(white)
}

pub fn run() -> DemoResult {
    let ctx = context()?;
    let white = white(&ctx)?;
    let ball = geometry::sphere(&ctx, 96)?;
    let floor = sweep(&ctx)?;
    let mut objects = vec![Instance {
        mesh: &floor,
        model: Mat4::IDENTITY,
        albedo: &white,
        tint: [0.28, 0.34, 0.42, 1.],
    }];
    for (x, z, radius, [r, g, b]) in [
        (-2.06, 0.03, 0.70, [0.87, 0.41, 0.17]),
        (-0.67, -0.85, 1.02, [0.76, 0.85, 0.89]),
        (1.46, -0.68, 0.98, [0.96, 0.72, 0.36]),
        (-0.43, 1.08, 0.70, [0.045, 0.47, 0.49]),
        (1.03, 1.15, 0.43, [0.66, 0.19, 0.12]),
    ] {
        objects.push(Instance {
            mesh: &ball,
            model: Mat4::from_translation(Vec3::new(x, radius, z))
                * Mat4::from_scale(Vec3::splat(radius)),
            albedo: &white,
            tint: [r, g, b, 1.],
        });
    }
    let view = View {
        camera: Mat4::from_rotation_x(0.31) * Mat4::from_translation(Vec3::new(0., -3.34, -7.75)),
        vertical_fov: 0.47,
        ..View::default()
    };
    let mut renderer = Renderer3D::new(&ctx);
    let target = ctx.create_texture(SIZE[0], SIZE[1])?;
    if let Some(receipt) = renderer.render(&target, SIZE, view, &objects)? {
        receipt.wait()?;
    }
    let path = "target/material-studio.png";
    target.readback()?.readback()?.save(path)?;
    println!("{path}");
    Ok(())
}
