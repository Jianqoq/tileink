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
fn aa_storage_is_budgeted_before_submission_and_released_on_disable() -> Result<()> {
    let ctx = graphics::context()?;
    let mut renderer = Renderer3D::new(&ctx);
    let scene = Scene3D::new(&ctx);
    let sky = solid(&ctx, Color::WHITE)?;
    for (mode, bytes) in [
        (AntiAliasing::Taa, 28),
        (AntiAliasing::Smaa, 12),
        (AntiAliasing::Fxaa, 4),
        (AntiAliasing::Off, 0),
    ] {
        renderer.set_anti_aliasing(mode);
        for size in [[15, 13], [23, 17]] {
            let target = ctx.create_texture(size[0], size[1])?;
            let exact = attachment_bytes(size, false)?
                + u64::from(size[0] * size[1]) * bytes
                + if mode == AntiAliasing::Smaa {
                    160 * 96 * 4
                } else {
                    0
                };
            let mut draw = |limit| {
                scene.render(
                    &mut renderer,
                    &target,
                    size,
                    View::default(),
                    Lighting::new(&sky),
                    RenderSettings {
                        surface_budget: Some(limit),
                        ..RenderSettings::default()
                    },
                )
            };
            assert!(draw(exact - 1).is_err());
            assert_eq!(draw(exact)?.wait()?.surface_bytes, exact);
        }
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn two_viewports_share_one_canvas_but_never_share_their_aa_mode() -> Result<()> {
    use peniko::kurbo::Rect;
    let ctx = graphics::context()?;
    let mut ui = NativeRenderer::with_context(&ctx, 194, 100)?;
    let mut left = Renderer3D::new(&ctx);
    let mut right = Renderer3D::new(&ctx);
    left.set_debug_view(DebugView::Albedo);
    right.set_debug_view(DebugView::Albedo);
    let first = ctx.create_texture(97, 97)?;
    let second = ctx.create_texture(97, 97)?;
    let white = solid(&ctx, Color::WHITE)?;
    let mesh = quad(&ctx)?;
    let draw = LitInstance {
        motion_id: 0,
        mesh: &mesh,
        material: Material::new(&white),
        model: Mat4::from_rotation_z(0.37),
    };
    let light = Lighting::new(&white);
    let mut reference = None;
    for mode in [
        AntiAliasing::Off,
        AntiAliasing::Fxaa,
        AntiAliasing::Smaa,
        AntiAliasing::Off,
    ] {
        left.set_anti_aliasing(mode);
        let mut canvas = Canvas::new(194, 100, 1.);
        for (x, renderer, target) in [(0., &mut left, &first), (97., &mut right, &second)] {
            for pass in renderer.render_lit(target, SIZE, View::default(), &[draw], light)? {
                pass.wait()?;
            }
            let image = target.clone();
            canvas.push_viewport(
                Rect::new(x, 0., x + 97., 97.),
                (97, 97),
                PatternSampling::Bilinear,
                move |_| Ok(image.clone()),
            );
        }
        canvas.push_rect(
            Rect::new(0., 97., 194., 100.),
            Radius::ZERO,
            Color::from_rgb8(16, 44, 80),
        );
        let image = ui.render_to_image(&canvas)?.readback()?;
        let mut halves = [Vec::new(), Vec::new()];
        for row in image.pixels[..194 * 97].as_chunks::<194>().0 {
            halves[0].extend_from_slice(&row[..97]);
            halves[1].extend_from_slice(&row[97..]);
        }
        assert_eq!(
            reference.get_or_insert_with(|| halves[1].clone()),
            &halves[1]
        );
        assert_eq!(halves[0] == halves[1], mode == AntiAliasing::Off);
        assert!(
            image.pixels[194 * 97..]
                .iter()
                .all(|v| v.to_le_bytes() == [16, 44, 80, 255])
        );
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn reconstruction_keeps_solid_interiors_and_filters_only_the_scene() -> Result<()> {
    let ctx = graphics::context()?;
    let target = ctx.create_texture(97, 97)?;
    let white = solid(&ctx, Color::WHITE)?;
    let mesh = quad(&ctx)?;
    let draw = LitInstance {
        motion_id: 0,
        mesh: &mesh,
        material: Material::new(&white),
        model: Mat4::from_rotation_z(0.37),
    };
    let mut renderer = Renderer3D::new(&ctx);
    renderer.set_debug_view(DebugView::Albedo);
    for mode in [
        AntiAliasing::Fxaa,
        AntiAliasing::Smaa,
        AntiAliasing::Taa,
        AntiAliasing::Off,
    ] {
        renderer.set_anti_aliasing(mode);
        for i in 0..if mode == AntiAliasing::Taa { 5 } else { 1 } {
            if i == 4 {
                renderer.reset_history();
            }
            let pixel = center(
                &mut renderer,
                &target,
                View::default(),
                &[draw],
                Lighting::new(&white),
            )?;
            assert_eq!(pixel, [255; 4]);
            let im = target.readback()?.readback()?;
            let partial = im
                .pixels
                .iter()
                .filter(|&&v| (1..255).contains(&(v >> 24)))
                .count();
            let expected = match mode {
                AntiAliasing::Off => false,
                AntiAliasing::Taa => i > 0 && i != 4,
                _ => true,
            };
            assert_eq!(
                partial > 0,
                expected,
                "{mode:?} frame {i} partial {partial}"
            );
        }
    }
    ctx.check_validation()?;
    Ok(())
}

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

#[test]
fn mapped_material_uses_linear_channels_and_address_modes_before_display() -> Result<()> {
    let ctx = graphics::context()?;
    let mut renderer = Renderer3D::new(&ctx);
    let target = ctx.create_texture(97, 97)?;
    let base = ctx.create_texture(2, 1)?;
    base.upload_rgba8(vec![255, 0, 0, 255, 0, 0, 255, 255])?
        .wait()?;
    let map = ctx.create_texture(1, 1)?;
    map.upload_rgba8(vec![255, 120, 80, 255])?.wait()?;
    let vertices = [[-1., -1.], [1., -1.], [1., 1.], [-1., 1.]].map(|[x, y]| Vertex {
        position: [x, y, 0.],
        normal: [0., 0., 1.],
        uv: [-0.25, 0.5],
    });
    let mesh = Mesh::new(&ctx, &vertices, &[0, 1, 2, 0, 2, 3])?;
    let mut plane = LitInstance {
        motion_id: 0,
        mesh: &mesh,
        model: Mat4::IDENTITY,
        material: Material {
            metallic_roughness: Some(&map),
            metallic: 0.25,
            roughness: 0.5,
            ..Material::new(&base)
        },
    };
    let light = Lighting::new(&base);
    renderer.set_debug_view(DebugView::Albedo);
    for (mode, expected) in [
        (AddressMode::Repeat, [0, 0, 255, 255]),
        (AddressMode::Mirror, [255, 0, 0, 255]),
        (AddressMode::Clamp, [255, 0, 0, 255]),
    ] {
        plane.material.address = [mode; 2];
        assert_eq!(
            center(&mut renderer, &target, View::default(), &[plane], light)?,
            expected
        );
    }
    for (mode, value) in [(DebugView::Roughness, 60), (DebugView::Metallic, 20)] {
        renderer.set_debug_view(mode);
        assert_eq!(
            center(&mut renderer, &target, View::default(), &[plane], light)?,
            [value, value, value, 255]
        );
    }
    ctx.check_validation()?;
    Ok(())
}

fn center(
    renderer: &mut Renderer3D,
    target: &NativeTexture,
    view: View,
    instances: &[LitInstance<'_>],
    light: Lighting<'_>,
) -> Result<[u8; 4]> {
    let receipts = renderer.render_lit(target, SIZE, view, instances, light)?;
    for receipt in receipts {
        receipt.wait()?;
    }
    let image = target.readback()?.readback()?;
    assert_eq!(image.pixels[0], 0);
    Ok(image.pixels[48 * 97 + 48].to_le_bytes())
}

#[test]
fn hdr_exposure_and_material_response_are_independent_of_canvas_color_encoding() -> Result<()> {
    let ctx = graphics::context()?;
    let target = ctx.create_texture(97, 97)?;
    let white = solid(&ctx, Color::WHITE)?;
    let sky = solid(&ctx, Color::from_rgb8(255, 0, 0))?;
    let mesh = quad(&ctx)?;
    let mut renderer = Renderer3D::new(&ctx);
    let mut plane = LitInstance {
        motion_id: 0,
        mesh: &mesh,
        model: Mat4::IDENTITY,
        material: Material::new(&white),
    };
    let view = View::default();
    let mut light = Lighting::new(&sky);
    light.irradiance = Vec3::ZERO;
    light.environment_scale = 4.;
    light.exposure = 0.05;
    let a = center(&mut renderer, &target, view, &[plane], light)?;
    assert_eq!(&a[1..], &[0, 0, 255]);
    // An incident red radiance of four at 1/20 exposure stays well above
    // the response of a wrongly saturated [0,1] intermediate.
    assert!((130..=170).contains(&a[0]), "{a:?}");
    light.exposure = 1.;
    let bright = center(&mut renderer, &target, view, &[plane], light)?;
    assert!(bright[0] > a[0] + 60);
    light.environment_scale = 0.;
    light.irradiance = Vec3::splat(1.);
    let diffuse = center(&mut renderer, &target, view, &[plane], light)?;
    assert_eq!(diffuse[0], diffuse[2]);
    plane.material.metallic = 1.;
    plane.material.roughness = 0.15;
    let metal = center(&mut renderer, &target, view, &[plane], light)?;
    assert!(metal[0] > diffuse[0]);
    plane.material.roughness = 1.;
    let matte = center(&mut renderer, &target, view, &[plane], light)?;
    assert!(matte[0] < diffuse[0]);
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn dielectric_gbuffer_overwrites_the_occluded_metal_regardless_of_draw_order() -> Result<()> {
    let ctx = graphics::context()?;
    let target = ctx.create_texture(97, 97)?;
    let white = solid(&ctx, Color::WHITE)?;
    let mesh = quad(&ctx)?;
    let mut renderer = Renderer3D::new(&ctx);
    let front = LitInstance {
        motion_id: 0,
        mesh: &mesh,
        model: Mat4::IDENTITY,
        material: Material::new(&white),
    };
    let back = LitInstance {
        motion_id: 1,
        model: Mat4::from_translation(-Vec3::Z),
        material: Material {
            metallic: 1.,
            roughness: 0.2,
            ..front.material
        },
        ..front
    };
    let light = Lighting {
        environment_scale: 0.,
        ..Lighting::new(&white)
    };
    let view = View {
        light: Vec3::new(1., 0., 1.),
        ..View::default()
    };
    let expected = center(&mut renderer, &target, view, &[front], light)?;
    for order in [[back, front], [front, back]] {
        assert_eq!(
            center(&mut renderer, &target, view, &order, light)?,
            expected
        );
    }
    Ok(())
}

#[test]
fn directional_shadow_changes_receiver_but_cutouts_do_not_cast() -> Result<()> {
    let ctx = graphics::context()?;
    let target = ctx.create_texture(97, 97)?;
    let white = solid(&ctx, Color::WHITE)?;
    let clear = solid(&ctx, Color::TRANSPARENT)?;
    let mesh = quad(&ctx)?;
    let mut renderer = Renderer3D::new(&ctx);
    let floor = LitInstance {
        motion_id: 0,
        mesh: &mesh,
        model: Mat4::IDENTITY,
        material: Material::new(&white),
    };
    let mut blocker = LitInstance {
        motion_id: 1,
        model: Mat4::from_translation(Vec3::new(0.5, 0., 0.5))
            * Mat4::from_scale(Vec3::splat(0.23)),
        ..floor
    };
    let view = View {
        light: Vec3::new(1., 0., 1.),
        ..View::default()
    };
    let mut light = Lighting::new(&white);
    light.environment_scale = 0.;
    light.shadow = Some(ShadowMap {
        center: Vec3::ZERO,
        radius: 1.6,
        bias: 0.003,
    });
    let lit = center(&mut renderer, &target, view, &[floor], light)?;
    let dark = center(&mut renderer, &target, view, &[floor, blocker], light)?;
    assert!(lit[0] > 120 && dark[0] < 15, "{lit:?} {dark:?}");
    blocker.material.albedo = &clear;
    blocker.material.alpha_cutoff = 0.5;
    assert_eq!(
        center(&mut renderer, &target, view, &[blocker, floor], light)?,
        lit
    );
    light.shadow = None;
    blocker.material.albedo = &white;
    assert_eq!(
        center(&mut renderer, &target, view, &[floor, blocker], light)?,
        lit
    );
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn invalid_inputs_are_rejected_before_gpu_writes_and_resize_can_resume() -> Result<()> {
    let ctx = graphics::context()?;
    let target = solid(&ctx, Color::WHITE)?;
    let sky = solid(&ctx, Color::BLACK)?;
    let mesh = quad(&ctx)?;
    let mut plane = LitInstance {
        motion_id: 0,
        mesh: &mesh,
        model: Mat4::IDENTITY,
        material: Material::new(&sky),
    };
    let mut renderer = Renderer3D::new(&ctx);
    let mut lighting = Lighting::new(&sky);
    let view = View::default();
    assert!(
        renderer
            .render_lit(&target, [0, 2], view, &[plane], lighting)?
            .is_empty()
    );
    for size in [[2, 2], [17, 9], [2, 2]] {
        let image = ctx.create_texture(size[0], size[1])?;
        for receipt in renderer.render_lit(&image, size, view, &[plane], lighting)? {
            receipt.wait()?;
        }
    }
    assert!(
        renderer
            .render_lit(&sky, [2, 2], view, &[plane], lighting)
            .is_err()
    );
    lighting.exposure = f32::NAN;
    assert!(
        renderer
            .render_lit(&target, [2, 2], view, &[plane], lighting)
            .is_err()
    );
    lighting.exposure = 1.;
    plane.material.metallic = -1.;
    assert!(
        renderer
            .render_lit(&target, [2, 2], view, &[plane], lighting)
            .is_err()
    );
    assert_eq!(target.readback()?.readback()?.pixels[0], u32::MAX);
    ctx.check_validation()?;
    Ok(())
}
