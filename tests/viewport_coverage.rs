#![cfg(tileink_native_runtime)]
#[path = "support/graphics.rs"]
mod graphics;
use peniko::Color;
use std::error::Error;
use tileink::{scene3d::*, *};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn solid(context: &NativeContext, color: Color) -> Result<NativeTexture> {
    let image = context.create_texture(2, 2)?;
    let mut renderer = NativeRenderer::with_context(context, 2, 2)?;
    renderer.set_clear_color(color);
    renderer
        .render_to_texture(&Canvas::new(2, 2, 1.), &image)?
        .wait()?;
    Ok(image)
}

fn quad(context: &NativeContext) -> Result<Mesh> {
    let vertices = [[-1., -1.], [1., -1.], [1., 1.], [-1., 1.]].map(|[x, y]| Vertex {
        position: [x, y, 0.],
        normal: [0., 0., 1.],
        uv: [0.5, 0.5],
    });
    Ok(Mesh::new(context, &vertices, &[0, 1, 2, 0, 2, 3])?)
}

const SIZE: [u32; 2] = [97, 97];

#[test]
fn multisample_resolve_preserves_interior_and_partial_edge_coverage() -> Result<()> {
    let ctx = graphics::context()?;
    let target = ctx.create_texture(97, 97)?;
    let white = solid(&ctx, Color::WHITE)?;
    let mesh = quad(&ctx)?;
    let draw = Instance {
        mesh: &mesh,
        albedo: &white,
        tint: [1.; 4],
        model: Mat4::from_rotation_z(0.37),
    };
    let mut renderer = Renderer3D::new(&ctx);
    use tileink::scene3d::Msaa;
    for msaa in [Msaa::Off, Msaa::X2, Msaa::X4, Msaa::X8, Msaa::Off] {
        let result = renderer.render_msaa(&target, SIZE, View::default(), &[draw], msaa);
        if !ctx.supports_msaa(msaa) {
            assert!(result.is_err());
            continue;
        }
        let receipt = result?;
        receipt.ok_or("missing draw")?.wait()?;
        let pixels = target.readback()?.readback()?.pixels;
        assert_eq!(pixels[48 * 97 + 48], u32::MAX);
        assert_eq!(pixels[0], 0);
        let mut partial = 0;
        for pixel in pixels {
            let [r, g, b, a] = pixel.to_le_bytes();
            assert_eq!([r, g, b], [a; 3]);
            if a != 0 && a != 255 {
                let n = msaa.samples();
                assert!((1..n).any(|i| (255 * i / n).abs_diff(u32::from(a)) <= 1));
                partial += 1;
            }
        }
        assert_eq!(partial > 0, msaa != Msaa::Off);
    }
    ctx.check_validation()?;
    Ok(())
}
