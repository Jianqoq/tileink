use super::*;
use crate::{NativeBackend, NativeContextOptions};

pub(crate) fn context() -> Result<NativeContext, NativeError> {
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
fn gpu_skin_morph_and_stream_reuse_match_reference() -> Result<(), NativeError> {
    use deform::*;
    let ctx = context()?;
    let v = Vertex {
        position: [0.25, 0., 0.],
        normal: [0., 1., 0.],
        uv: [0.; 2],
    };
    let influence = Influence {
        joints: [0, 1, 0, 0],
        weights: [0.25, 0.75, 0., 0.],
    };
    let delta = MorphDelta {
        position: [1., 0., 0.],
        ..Default::default()
    };
    let (d, upload) = Deformer::upload(
        &ctx,
        &[v; 257],
        &[pbr::Attributes::default(); 257],
        &[influence; 257],
        &[delta; 257],
    )?;
    upload.wait()?;
    let stream = d.stream()?;
    let mut pose = Pose {
        weights: vec![0.5],
        joints: vec![Mat4::IDENTITY],
        ..Pose::default()
    };
    assert!(d.evaluate(&pose, &stream).is_err());
    pose.joints
        .push(Mat4::from_rotation_z(std::f32::consts::FRAC_PI_2));
    for value in [0.5, -0.25, 1.] {
        pose.weights[0] = value;
        let submission = d.evaluate(&pose, &stream)?;
        let mut vertices = [v; 257];
        let mut attrs = [pbr::Attributes::default(); 257];
        assert!(stream.snapshot(&mut vertices[..255], &mut attrs).is_err());
        stream.snapshot(&mut vertices, &mut attrs)?;
        let mut read = ComputeBatch::new();
        let id = read
            .import_texture(&stream.storage.texture(&ctx)?)
            .map_err(NativeError::Recording)?;
        read.readback(id).map_err(NativeError::Recording)?;
        let data = ctx.submit_compute(&read)?.readback()?;
        submission.wait()?;
        let reference = Vec3::new(0.25, 0.75, 0.) * (0.25 + value);
        for i in [0, 255, 256] {
            let at = i * 48;
            let p = Vec3::from(bytemuck::pod_read_unaligned::<[f32; 3]>(
                &data[0][at..at + 12],
            ));
            assert!(reference.abs_diff_eq(p, 1e-5), "{reference:?} vs {p:?}");
            assert_eq!(vertices[i].position, p.to_array());
            assert_eq!(vertices[i].uv, v.uv);
            assert_eq!(attrs[i].color, [1.; 4]);
            let n = Vec3::from(bytemuck::pod_read_unaligned::<[f32; 3]>(
                &data[0][at + 16..at + 28],
            ));
            assert!(Vec3::new(-0.75, 0.25, 0.).normalize().abs_diff_eq(n, 1e-5));
            assert_eq!(vertices[i].normal, n.to_array());
        }
    }
    ctx.check_validation()
}
#[test]
fn gpu_skin_batches_apply_inverse_mesh_and_inverse_bind_in_the_correct_order()
-> Result<(), NativeError> {
    use deform::*;
    let mut ctx = context()?;
    let timed = ctx.capabilities().gpu_timestamps;
    ctx.set_gpu_timing(timed)?;
    let v = Vertex {
        position: [1., 0., 0.],
        normal: [0., 1., 0.],
        uv: [0.; 2],
    };
    let (d, upload) = Deformer::upload(
        &ctx,
        &[v],
        &[pbr::Attributes::default()],
        &[Influence {
            joints: [0; 4],
            weights: [1., 0., 0., 0.],
        }],
        &[],
    )?;
    upload.wait()?;
    let a = d.stream()?;
    let b = d.stream()?;
    let c = d.stream()?;
    let pose = Pose {
        inverse_mesh: Mat4::from_translation(Vec3::X * 3.),
        joints: vec![Mat4::from_rotation_z(std::f32::consts::FRAC_PI_2)],
        inverse_bind: vec![Mat4::from_translation(Vec3::X * 2.)],
        weights: vec![],
    };
    let plain = Pose {
        joints: vec![Mat4::IDENTITY; 5],
        ..Pose::default()
    };
    let job = |output| Binding {
        deformer: &d,
        pose: &pose,
        output,
    };
    assert!(evaluate_batch(&[]).is_err());
    assert!(evaluate_batch(&[job(&a), job(&a)]).is_err());
    let mut distinct = evaluate_batch(&[
        job(&b),
        Binding {
            deformer: &d,
            pose: &plain,
            output: &a,
        },
    ])?;
    let pair = distinct.take_resources().map(|r| r.uploads);
    distinct.wait()?;
    let mut submitted = evaluate_batch(&[
        job(&c),
        Binding {
            deformer: &d,
            pose: &plain,
            output: &a,
        },
        job(&b),
    ])?;
    // Non-adjacent primitives may refer to the same joint palette. The
    // distinct pose between them still needs its own joint offset.
    let uploads = submitted.take_resources().map(|r| r.uploads);
    submitted.wait()?;
    if timed {
        assert_eq!(uploads, Some(pair.expect("profiled pair") + 16));
    }
    let mut batch = ComputeBatch::new();
    for s in [&a, &b, &c] {
        let id = batch
            .import_texture(&s.storage.texture(&ctx)?)
            .map_err(NativeError::Recording)?;
        batch.readback(id).map_err(NativeError::Recording)?;
    }
    let images = ctx.submit_compute(&batch)?.readback()?;
    for (pixels, expected) in
        images
            .iter()
            .zip([Vec3::X, Vec3::new(3., 3., 0.), Vec3::new(3., 3., 0.)])
    {
        let p = Vec3::from(bytemuck::pod_read_unaligned::<[f32; 3]>(&pixels[..12]));
        assert!(p.abs_diff_eq(expected, 1e-5), "{p:?}");
    }
    ctx.check_validation()
}

#[test]
fn gpu_skin_packed_morph_weights_cross_rows_and_clear_between_poses() -> Result<(), NativeError> {
    use deform::*;
    let ctx = context()?;
    let v = Vertex {
        position: [0.; 3],
        normal: [0., 1., 0.],
        uv: [0.; 2],
    };
    let mut targets = vec![MorphDelta::default(); 256];
    for (index, t) in targets.iter_mut().enumerate() {
        t.position = [(index + 1) as f32, 0., 0.];
    }
    let (d, bind) = Deformer::upload(&ctx, &[v], &[pbr::Attributes::default()], &[], &targets)?;
    let stream = d.stream()?;
    let mut weights = vec![0.; 256];
    weights[0] = 1.;
    weights[3] = 0.5;
    weights[4] = -1.;
    weights[255] = 0.25;
    for (weights, expected) in [(weights, 62.), (vec![], 0.)] {
        let submitted = d.evaluate(
            &Pose {
                weights,
                ..Pose::default()
            },
            &stream,
        )?;
        let mut data = [v];
        stream.snapshot(&mut data, &mut [pbr::Attributes::default()])?;
        assert_eq!(data[0].position, [expected, 0., 0.]);
        submitted.wait()?;
    }
    bind.wait()?;
    ctx.check_validation()
}

#[test]
fn rejected_frame_leaves_no_pending_visibility_pass() -> Result<(), NativeError> {
    let ctx = context()?;
    let mut renderer = Renderer3D::new(&ctx);
    let dst = ctx.create_texture(3, 4)?;
    assert!(renderer.render(&dst, [8, 8], View::default(), &[]).is_err());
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
        albedo: &texture,
        tint: [1.; 4],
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
    let dst = ctx.create_texture(8, 8)?;
    let (atlas, receipt) = pbr::Atlas::upload(&ctx, [])?;
    receipt.wait()?;
    pbr::Scene {
        atlas: &atlas,
        materials: &[],
        instances: &[],
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    }
    .render(
        &mut renderer,
        &dst,
        [8, 8],
        View::default(),
        pbr::Scenery::default(),
    )?
    .wait()?;
    ctx.check_validation()?;
    drop((atlas, dst, ctx));
    drop(renderer);
    Ok(())
}

#[cfg(any(feature = "dx12", feature = "vulkan"))]
#[test]
fn material_warmup_is_nonblocking_shared_and_joins_before_teardown() -> Result<(), NativeError> {
    let ctx = context()?;
    let key = pbr::MaterialPipeline::default();
    assert!(!key.prepare(&ctx)?);
    let other = ctx.clone();
    let until = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while !key.prepare(&other)? {
        assert!(std::time::Instant::now() < until);
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert!(key.prepare(&ctx)?);
    assert_eq!(ctx.pipelines.len(), 1);
    let hdr = pbr::MaterialPipeline { hdr: true, ..key };
    assert!(!hdr.prepare(&ctx)?);
    let spec = graphics::SurfaceKey {
        size: [32, 32],
        blend: false,
        hdr: true,
        samples: 1,
        program: graphics::Program::Surface,
    };
    let _surface = ctx
        .adapter
        .graphics_surface(spec, &ctx.pipelines)
        .map_err(NativeError::Recording)?;
    assert!(hdr.prepare(&ctx)?);
    assert_eq!(ctx.pipelines.len(), 2);
    ctx.check_validation()?;
    let retiring = context()?;
    assert!(!key.prepare(&retiring)?);
    drop(retiring);
    Ok(())
}

#[test]
fn abandoned_submissions_retire_without_stealing_live_readbacks() -> Result<(), NativeError> {
    let ctx = context()?;
    let texture = ctx.create_texture(1, 1)?;
    texture.upload_rgba8(vec![7, 11, 13, 255])?.wait()?;
    let live = texture.readback()?;
    for _ in 0..8 {
        drop(texture.readback()?);
    }
    texture.upload_rgba8(vec![0; 4])?.wait()?;
    assert_eq!(ctx.adapter.pending_count(), 1);
    assert_eq!(
        live.readback()?.pixels,
        vec![u32::from_le_bytes([7, 11, 13, 255])]
    );
    assert_eq!(ctx.adapter.pending_count(), 0);
    ctx.check_validation()?;
    Ok(())
}
