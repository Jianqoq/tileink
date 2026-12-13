#![cfg(tileink_native_runtime)]
use std::error::Error;
#[path = "support/graphics.rs"]
mod graphics;
use graphics::context;
use tileink::{scene3d::*, *};

const fn vertex(x: f32, y: f32, z: f32) -> Vertex {
    Vertex {
        position: [x, y, z],
        normal: [0., 0., 1.],
        uv: [0.5, 0.5],
    }
}

#[test]
fn indexed_intersections_clip_resize_pause_and_resume() -> Result<(), Box<dyn Error>> {
    let ctx = context()?;
    let mut renderer = Renderer3D::new(&ctx);
    let white = ctx.create_texture(2, 2)?;
    let mut ui = NativeRenderer::with_context(&ctx, 2, 2)?;
    ui.set_clear_color(peniko::Color::WHITE);
    let ready = ui.render_to_texture(&Canvas::new(2, 2, 1.), &white)?;
    let make_mesh = |z| {
        Mesh::new(
            &ctx,
            &[vertex(-1., -1., z), vertex(1., -1., -z), vertex(0., 1., 0.)],
            &[0, 1, 2],
        )
    };
    let left = make_mesh(0.6)?;
    let right = make_mesh(-0.6)?;
    let red = Instance {
        mesh: &left,
        model: Mat4::IDENTITY,
        albedo: &white,
        tint: [1., 0., 0., 1.],
    };
    let blue = Instance {
        mesh: &right,
        tint: [0., 0., 1., 1.],
        ..red
    };
    let view = View::default();
    for size in [[96, 96], [144, 112], [96, 96]] {
        let target = ctx.create_texture(size[0], size[1])?;
        let draw = renderer
            .render(&target, size, view, &[red, blue])?
            .ok_or("paused")?;
        let first = target.readback()?;
        assert!(
            renderer
                .render(&target, [0, size[1]], view, &[red])?
                .is_none()
        );
        let reversed = renderer
            .render(&target, size, view, &[blue, red])?
            .ok_or("paused")?;
        let second = target.readback()?;
        draw.wait()?;
        reversed.wait()?;
        let a = first.readback()?;
        let b = second.readback()?;
        assert_eq!(a.pixels, b.pixels);
        let center = ((size[1] / 2) * size[0] + size[0] / 2) as usize;
        assert_eq!(a.pixels[center - 6].to_le_bytes(), [255, 0, 0, 255]);
        assert_eq!(a.pixels[center + 6].to_le_bytes(), [0, 0, 255, 255]);
        assert_eq!(a.pixels[0], 0);
        let clipped = View { near: 3., ..view };
        renderer
            .render(&target, size, clipped, &[red])?
            .ok_or("paused")?
            .wait()?;
        let image = target.readback()?.readback()?;
        assert_eq!(image.pixels[center - 6], 0);
        assert_ne!(image.pixels[center + 6], 0);
        let away = View {
            camera: Mat4::from_translation(Vec3::new(10., 0., -3.)),
            ..view
        };
        renderer
            .render(&target, size, away, &[red])?
            .ok_or("paused")?
            .wait()?;
        assert!(
            target
                .readback()?
                .readback()?
                .pixels
                .iter()
                .all(|&p| p == 0)
        );
        let replacement = ctx.create_texture(2, 2)?;
        ui.set_clear_color(peniko::Color::from_rgb8(0, 255, 0));
        let update = ui.render_to_texture(&Canvas::new(2, 2, 1.), &replacement)?;
        let green = Instance {
            albedo: &replacement,
            tint: [1.; 4],
            ..red
        };
        renderer
            .render(&target, size, view, &[green])?
            .ok_or("paused")?
            .wait()?;
        update.wait()?;
        assert_eq!(
            target.readback()?.readback()?.pixels[center].to_le_bytes(),
            [0, 255, 0, 255]
        );
        assert!(
            renderer
                .render(
                    &target,
                    size,
                    view,
                    &[Instance {
                        albedo: &target,
                        ..red
                    }]
                )
                .is_err()
        );
        assert!(
            renderer
                .render(&target, size, View { near: 0., ..view }, &[red])
                .is_err()
        );
    }
    ready.wait()?;
    assert!(Mesh::new(&ctx, &[vertex(0., 0., 0.)], &[0, 1, 2]).is_err());
    assert!(Mesh::new(&ctx, &[vertex(0., 0., 0.)], &[0, 0]).is_err());
    ctx.check_validation()?;
    Ok(())
}
