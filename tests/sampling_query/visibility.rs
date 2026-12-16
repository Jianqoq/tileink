use super::*;
#[test]
fn visibility_needs_no_endpoint_and_respects_depth_convention_and_masks() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let albedo = ctx.create_texture(1, 1)?;
    let source = layers(&ctx, &chain, &albedo, &[0.25, 0.75])?;
    let mut cache = QueryCache::new(&d);
    let v = source.queries(&mut cache, |id| QueryFlags {
        mask: 1 << id,
        endpoints: false,
    })?;
    let mut pipeline = GpuVisibility::new(&d, [1, 1])?;
    for (reverse, mask, z) in [
        (false, 3, 0.25),
        (true, 3, 0.75),
        (true, 1, 0.25),
        (false, 0, 0.),
    ] {
        pipeline
            .run(
                v,
                PrimaryCamera {
                    reverse_z: reverse,
                    mask,
                    ..Default::default()
                },
            )?
            .wait()?;
        let out = d.read_f32(pipeline.hits())?;
        assert_eq!(out[3], [0., 0., z, if mask == 0 { 0. } else { 1. }]);
    }
    assert!(
        pipeline
            .run(
                v,
                PrimaryCamera {
                    view_projection: Mat4::ZERO,
                    ..Default::default()
                }
            )
            .is_err()
    );
    let vp = glam::camera::lh::proj::directx::perspective_infinite_reverse(1., 1., 0.1);
    pipeline
        .run(
            v,
            PrimaryCamera {
                view_projection: vp,
                reverse_z: true,
                ..Default::default()
            },
        )?
        .wait()?;
    let out = d.read_f32(pipeline.hits())?;
    assert!((out[0][3] - 0.15).abs() < 1e-5);
    Ok(())
}

#[test]
fn surface_reconstruction_interpolates_world_frame_color_and_uv_footprint() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mut verts = vertices();
    for v in &mut verts {
        v.uv = [v.position[0] / 8. + 0.5, v.position[1] / 8. + 0.5];
        v.normal = [1., 0., 1.];
    }
    let mesh = Mesh::new(&ctx, &verts, QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let mut scene = Scene3D::new(&ctx);
    let mut inst = layer(&chain, &tex, 0.5);
    inst.model *= Mat4::from_scale(Vec3::new(-2., 1., 1.));
    scene.set(1, inst)?;
    let mut cache = QueryCache::new(&d);
    let v = scene.tracked_queries(&mut cache)?;
    let mut pass = GpuVisibility::new(&d, [1, 1])?;
    pass.enable_surfaces()?;
    pass.run(v, PrimaryCamera::default())?.wait()?;
    let s = d.read_f32(pass.surfaces().ok_or("no surfaces")?)?;
    assert_eq!(s[2], [1.; 4]);
    assert_eq!(s[3], [0.5, 0.5, 0., 0.]);
    assert_eq!(s[5], [-0.125, 0., 0., 0.]);
    assert_eq!(s[7], [0., -0.25, 0., 0.]);
    assert!((s[0][0] - 0.447_213_6).abs() < 1e-5);
    assert!((s[0][2] + 0.894_427_2).abs() < 1e-5);
    assert!((s[0][0] * s[1][0] + s[0][2] * s[1][2]).abs() < 1e-5);
    pass.run(
        v,
        PrimaryCamera {
            mask: 0,
            ..Default::default()
        },
    )?
    .wait()?;
    assert!(
        d.read_f32(pass.surfaces().ok_or("no surfaces")?)?
            .iter()
            .all(|v| *v == [0.; 4])
    );
    Ok(())
}

#[test]
fn material_maps_distinguish_linear_data_from_srgb_and_obey_slot_changes() -> Result<()> {
    use tileink::scene3d::{AddressMode, Msaa, pbr};
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::with_attributes(&ctx, &vertices(), QUAD, &[pbr::Attributes::default(); 4])?;
    let chain = LodChain::new(&mesh);
    let (atlas, job) = pbr::Atlas::upload(&ctx, [([1, 1], &[128u8, 64, 255, 255][..])])?;
    job.wait()?;
    let mut m = pbr::Material {
        metallic: 0.4,
        roughness: 0.5,
        transmission: 0.25,
        ..Default::default()
    };
    let map = pbr::Map {
        image: 0,
        uv: 0,
        address: [AddressMode::Repeat; 2],
        nearest: false,
        minification: pbr::Minification::default(),
        offset: [-1., 0.],
        scale: [1.; 2],
        rotation: 0.,
    };
    m.maps[0] = Some(map);
    m.maps[1] = Some(map);
    let materials = [pbr::Material::default(), m];
    let mut cache = QueryCache::new(&d);
    let mut pass = GpuVisibility::new(&d, [1, 1])?;
    pass.set_materials(&atlas, &materials)?;
    for slot in [0, 1] {
        let instances = [pbr::Instance {
            motion_id: 1,
            material: slot,
            geometry: &chain,
            model: Mat4::from_translation(Vec3::Z * 0.5),
        }];
        let scene = pbr::Scene {
            instances: &instances,
            materials: &materials,
            atlas: &atlas,
            msaa: Msaa::Off,
            max_error_pixels: 0.,
            max_transparent_layers: 1,
        };
        let view = scene.queries(&mut cache, |_| QueryFlags::default())?;
        pass.run(view, PrimaryCamera::default())?.wait()?;
        let out = d.read_f32(pass.materials().ok_or("material output")?)?;
        if slot == 0 {
            assert_eq!(out[0], [1.; 4]);
        } else {
            assert!((out[0][0] - 0.21586).abs() < 0.0001);
            assert!((out[1][0] - 0.4).abs() < 0.0001);
            assert!((out[1][1] - 32. / 255.).abs() < 0.0001);
            assert_eq!(out[8][2], 0.25);
        }
    }
    Ok(())
}

#[test]
fn motion_tracks_rigid_morph_and_skin_and_resets_on_cut() -> Result<()> {
    use tileink::scene3d::{
        deform::{Deformer, Influence, MorphDelta, Pose},
        pbr::Attributes,
    };
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let verts = vertices();
    let mesh = Mesh::new(&ctx, &verts, QUAD)?;
    let (driver, job) = Deformer::upload(
        &ctx,
        &verts,
        &[Attributes::default(); 4],
        &[Influence {
            joints: [0; 4],
            weights: [1., 0., 0., 0.],
        }; 4],
        &[MorphDelta {
            position: [0.25, 0., 0.],
            ..Default::default()
        }; 4],
    )?;
    job.wait()?;
    let stream = driver.stream()?;
    let chain = LodChain::new(&mesh).with_stream(&stream, None)?;
    let tex = ctx.create_texture(1, 1)?;
    let mut source = Scene3D::new(&ctx);
    for dense in [false, true] {
        let mut cache = QueryCache::new(&d);
        let mut v = GpuVisibility::new(&d, [8, 2])?;
        v.enable_motion();
        for (i, (x, morph, joint, generation, expected)) in [
            (0., 0., 0., 0, 0.),
            (0.25, 0., 0., 0, -1.),
            (0.25, 1., 0., 0, -1.),
            (0.25, 1., 0.5, 0, -2.),
            (0., 0., 0., 1, 0.),
        ]
        .into_iter()
        .enumerate()
        {
            driver
                .evaluate(
                    &Pose {
                        joints: vec![Mat4::from_translation(Vec3::X * joint)],
                        inverse_mesh: Mat4::IDENTITY,
                        inverse_bind: vec![Mat4::IDENTITY],
                        weights: vec![morph],
                    },
                    &stream,
                )?
                .wait()?;
            let mut item = layer(&chain, &tex, 0.5);
            item.model.w_axis.x = x;
            source.set(0, item)?;
            let view = if dense && i > 0 {
                let rows = d.upload(
                    [1, 3],
                    &[[1., 0., 0., x], [0., 1., 0., 0.], [0., 0., 1., 0.5]],
                )?;
                cache.gpu_transforms(&rows)?
            } else {
                source.queries(&mut cache, |_| QueryFlags::default())?
            };
            v.run(
                view,
                PrimaryCamera {
                    generation,
                    ..Default::default()
                },
            )?
            .wait()?;
            let out = d.read_f32(v.hits())?;
            assert!(
                (out[35][0] - expected).abs() < 1e-4,
                "step {i}: {:?}",
                out[35]
            );
        }
    }
    Ok(())
}

#[test]
fn diagnostic_views_share_visibility_and_reject_missing_inputs() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let source = layers(&ctx, &chain, &tex, &[0.75, 0.25])?;
    let mut cache = QueryCache::new(&d);
    let mut pass = GpuVisibility::new(&d, [1, 1])?;
    assert!(pass.inspect(Some(DebugView::BaseColor)).is_err());
    for mode in [TlasMode::Standard, TlasMode::Partitioned] {
        if mode == TlasMode::Partitioned && !d.supports_partitioned_queries() {
            continue;
        }
        cache.policy.tlas.mode = mode;
        cache.policy.tlas.group_size = 1;
        let v = source.tracked_queries(&mut cache)?;
        for view in [
            DebugView::Partition,
            DebugView::Instance,
            DebugView::Depth,
            DebugView::GeometricNormal,
        ] {
            pass.inspect(Some(view))?;
            pass.run(v, PrimaryCamera::default())?.wait()?;
            let rgba = d.read_f32(pass.debug_texture().ok_or("debug view")?)?[0];
            assert_eq!(rgba[3], 1.);
            if view == DebugView::GeometricNormal {
                assert_eq!(rgba, [0.5, 0.5, 0., 1.]);
            }
            if view == DebugView::Depth {
                assert!((rgba[0] - 0.2).abs() < 1e-5);
            }
        }
    }
    pass.inspect(None)?;
    assert!(pass.debug_texture().is_none());
    Ok(())
}

#[test]
fn odd_grid_projection_matches_float_reciprocal_pixel_centers() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let scene = layers(&ctx, &chain, &tex, &[0.5])?;
    let mut cache = QueryCache::new(&d);
    let v = scene.tracked_queries(&mut cache)?;
    let mut pass = GpuVisibility::new(&d, [811, 1])?;
    pass.run(v, PrimaryCamera::default())?.wait()?;
    let data = d.read_f32(pass.hits())?;
    for (x, h) in data[3 * 811..].iter().enumerate() {
        let expected = (x as f32 + 0.5) * (2. / 811.) - 1.;
        assert!((h[0] - expected).abs() <= f32::EPSILON);
        assert_eq!(h[3], 1.);
    }
    Ok(())
}
