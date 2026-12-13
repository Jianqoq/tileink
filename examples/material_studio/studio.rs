use super::device::{DemoResult, context};
use peniko::{Color, kurbo::Rect};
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

fn inputs(ctx: &NativeContext) -> DemoResult<(NativeTexture, NativeTexture)> {
    let white = ctx.create_texture(1, 1)?;
    let mut renderer = NativeRenderer::with_context(ctx, 1, 1)?;
    renderer.set_clear_color(Color::WHITE);
    renderer
        .render_to_texture(&Canvas::new(1, 1, 1.), &white)?
        .wait()?;
    let studio = ctx.create_texture(512, 256)?;
    let mut c = Canvas::new(512, 256, 1.);
    let mut paint = |rect, color| c.push_rect(rect, Radius::ZERO, color);
    paint(Rect::new(0., 0., 512., 128.), Color::from_rgb8(74, 94, 125));
    paint(
        Rect::new(0., 128., 512., 256.),
        Color::from_rgb8(34, 40, 53),
    );
    // Rectangular emitters reflected by the smooth conductors.
    for x in [34., 132., 330., 430.] {
        paint(
            Rect::new(x, 35., x + 41., 107.),
            Color::from_rgb8(254, 240, 214),
        );
    }
    paint(
        Rect::new(225., 75., 265., 125.),
        Color::from_rgb8(159, 214, 255),
    );
    renderer.render_to_texture(&c, &studio)?.wait()?;
    Ok((white, studio))
}

pub fn run() -> DemoResult {
    let ctx = context()?;
    let (white, sky) = inputs(&ctx)?;
    let ball = geometry::sphere(&ctx, 96)?;
    let floor = sweep(&ctx)?;
    let mut objects = vec![LitInstance {
        motion_id: 0,
        mesh: &floor,
        model: Mat4::IDENTITY,
        material: Material {
            base_color: [0.28, 0.34, 0.42],
            roughness: 0.88,
            ..Material::new(&white)
        },
    }];
    for (x, z, radius, base_color, metallic, roughness) in [
        (-2.06, 0.03, 0.70, [0.87, 0.41, 0.17], 1., 0.23),
        (-0.67, -0.85, 1.02, [0.76, 0.85, 0.89], 0., 0.58),
        (1.46, -0.68, 0.98, [0.96, 0.72, 0.36], 1., 0.15),
        (-0.43, 1.08, 0.70, [0.045, 0.47, 0.49], 0., 0.22),
        (1.03, 1.15, 0.43, [0.66, 0.19, 0.12], 0., 0.85),
    ] {
        objects.push(LitInstance {
            motion_id: objects.len() as u64,
            mesh: &ball,
            model: Mat4::from_translation(Vec3::new(x, radius, z))
                * Mat4::from_scale(Vec3::splat(radius)),
            material: Material {
                base_color,
                metallic,
                roughness,
                ..Material::new(&white)
            },
        });
    }
    let view = View {
        camera: Mat4::from_rotation_x(0.31) * Mat4::from_translation(Vec3::new(0., -3.34, -7.75)),
        light: Vec3::new(-0.75, 1., 0.47),
        vertical_fov: 0.47,
        ..View::default()
    };
    let mut light = Lighting::new(&sky);
    light.environment_scale = 2.5;
    light.irradiance = Vec3::new(3.9, 3.7, 3.4);
    light.samples = 64;
    light.shadow = Some(ShadowMap {
        center: Vec3::ZERO,
        radius: 5.,
        bias: 0.0003,
    });
    let mut renderer = Renderer3D::new(&ctx);
    let target = ctx.create_texture(SIZE[0], SIZE[1])?;
    for (name, lighting) in [
        ("studio", light),
        (
            "direct",
            Lighting {
                environment_scale: 0.,
                ..light
            },
        ),
        (
            "unshadowed",
            Lighting {
                shadow: None,
                ..light
            },
        ),
        (
            "highlights",
            Lighting {
                exposure: 0.25,
                ..light
            },
        ),
    ] {
        for receipt in renderer.render_lit(&target, SIZE, view, &objects, lighting)? {
            receipt.wait()?;
        }
        let path = format!("target/material-{name}.png");
        target.readback()?.readback()?.save(&path)?;
        println!("{path}");
    }
    Ok(())
}
