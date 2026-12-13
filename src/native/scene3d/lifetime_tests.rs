use super::*;
use crate::{NativeBackend, NativeContextOptions};

fn context() -> Result<NativeContext, NativeError> {
    let backend = if cfg!(feature = "dx12") {
        NativeBackend::Dx12
    } else if cfg!(feature = "vulkan") {
        NativeBackend::Vulkan
    } else {
        NativeBackend::Metal
    };
    NativeContext::new(
        backend,
        &NativeContextOptions {
            physical_adapter: std::env::var("TILEINK_NATIVE_GPU").ok(),
            validation: cfg!(feature = "vulkan")
                && std::env::var_os("TILEINK_TEST_VALIDATION").is_some(),
        },
    )
}
#[test]
fn smaa_resize_retires_every_lookup_upload() -> Result<(), NativeError> {
    let ctx = context()?;
    let mut renderer = Renderer3D::new(&ctx);
    let env = ctx.create_texture(1, 1)?;
    env.upload_rgba8(vec![255; 4])?.wait()?;
    renderer.set_anti_aliasing(AntiAliasing::Smaa);
    for width in [11, 17, 13] {
        let dst = ctx.create_texture(width, 12)?;
        for receipt in
            renderer.render_lit(&dst, [width, 12], View::default(), &[], Lighting::new(&env))?
        {
            receipt.wait()?;
        }
        assert_eq!(ctx.adapter.pending_count(), 0);
        assert_eq!(ctx.pipelines.len(), 1);
    }
    ctx.check_validation()
}

#[test]
fn rejected_taa_frame_leaves_no_pending_visibility_pass() -> Result<(), NativeError> {
    let ctx = context()?;
    let mut renderer = Renderer3D::new(&ctx);
    let env = ctx.create_texture(1, 1)?;
    env.upload_rgba8(vec![255; 4])?.wait()?;
    let dst = ctx.create_texture(3, 4)?;
    renderer.set_anti_aliasing(AntiAliasing::Taa);
    assert!(
        renderer
            .render_lit(&dst, [8, 8], View::default(), &[], Lighting::new(&env))
            .is_err()
    );
    assert_eq!(ctx.adapter.pending_count(), 0);
    ctx.check_validation()
}
#[test]
fn invalid_layout_preserves_scene_entry() -> Result<(), NativeError> {
    let ctx = context()?;
    let verts = [[0., 0.], [1., 0.], [0., 1.]].map(|[x, y]| Vertex {
        position: [x, y, 0.],
        normal: [0., 0., 1.],
        uv: [x, y],
    });
    let basic = Mesh::new(&ctx, &verts, &[0, 1, 2])?;
    let extended =
        Mesh::with_attributes(&ctx, &verts, &[0, 1, 2], &[pbr::Attributes::default(); 3])?;
    let chain = LodChain::new(&basic);
    let rejected = LodChain::new(&extended);
    let texture = ctx.create_texture(1, 1)?;
    texture.upload_rgba8(vec![255; 4])?.wait()?;
    let mut scene = Scene3D::new(&ctx);
    let instance = SceneInstance {
        geometry: &chain,
        model: Mat4::IDENTITY,
        material: Material::new(&texture),
    };
    scene.set(42, instance)?;
    let revision = scene.revision();
    assert!(
        scene
            .set(
                42,
                SceneInstance {
                    geometry: &rejected,
                    ..instance
                }
            )
            .is_err()
    );
    assert_eq!(scene.revision(), revision);
    ctx.check_validation()
}

#[test]
fn renderer_releases_pbr_attachments_before_its_last_device_owner() -> Result<(), NativeError> {
    let ctx = context()?;
    let mut renderer = Renderer3D::new(&ctx);
    let env = ctx.create_texture(1, 1)?;
    env.upload_rgba8(vec![255; 4])?.wait()?;
    let dst = ctx.create_texture(8, 8)?;
    let (atlas, receipt) = pbr::Atlas::upload(&ctx, [])?;
    receipt.wait()?;
    pbr::Scene {
        atlas: &atlas,
        materials: &[],
        instances: &[],
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        contact_radius: 0.,
        max_transparent_layers: 1,
    }
    .render(
        &mut renderer,
        &dst,
        [8, 8],
        View::default(),
        Lighting::new(&env),
    )?
    .wait()?;
    ctx.check_validation()?;
    drop((atlas, dst, env, ctx));
    drop(renderer);
    Ok(())
}
