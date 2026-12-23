//! Regressions for independently selected index levels over one animated stream.
use super::*;
use tileink::scene3d::{
    Msaa, Renderer3D, View,
    deform::{PoseLevel, PoseSource, PoseView, Stream, simplify_pose},
    pbr,
};

fn surface() -> (Vec<Vertex>, Vec<u32>, Vec<PoseLevel>) {
    let vertices = [
        [-1., -1., 0.],
        [1., -1., 0.],
        [0., 1., 0.],
        [0., -1., 0.],
        [0., 0., 0.],
    ]
    .map(|position| Vertex {
        position,
        normal: [0., 0., 1.],
        uv: [0.; 2],
    });
    let levels = vec![
        PoseLevel {
            indices: vec![0, 3, 2, 3, 1, 2],
            error: 0.09,
        },
        PoseLevel {
            indices: vec![0, 1, 2],
            error: 0.36,
        },
    ];
    (
        vertices.to_vec(),
        vec![0, 3, 4, 3, 1, 4, 1, 2, 4, 2, 0, 4],
        levels,
    )
}

#[test]
fn pose_lod_static_weld_preserves_every_corner_and_rejects_invalid_indices() -> Result<()> {
    let (mut v, _, _) = surface();
    v.push(v[0]);
    v.push(Vertex {
        normal: [0., 0., -1.],
        ..v[0]
    });
    v.push(Vertex {
        uv: [1., 0.],
        ..v[0]
    });
    let mut indices = [5, 1, 2, 0, 1, 2, 6, 1, 2, 7, 1, 2];
    let corners = indices.map(|i| v[i as usize]);
    assert_eq!(Mesh::deduplicate_static(&mut v, &mut indices)?, 3);
    assert_eq!(indices[0], indices[3]);
    assert_ne!(indices[0], indices[6]);
    assert_ne!(indices[0], indices[9]);
    let packed = indices.map(|i| v[i as usize]);
    assert_eq!(bytemuck::bytes_of(&corners), bytemuck::bytes_of(&packed));
    assert_eq!(Mesh::deduplicate_static(&mut v, &mut indices)?, 0);
    indices[2] = u32::MAX;
    let before = indices;
    assert!(Mesh::deduplicate_static(&mut v, &mut indices).is_err());
    assert_eq!(indices, before);
    assert_eq!(v.len(), 5);
    Ok(())
}

#[test]
fn pose_lod_uses_conservative_projection_for_scaled_and_offscreen_instances() -> Result<()> {
    let eye = View::default();
    let v = PoseView::new(eye, [1920, 1080], 1.)?;
    let b = [Vec3::splat(-1.), Vec3::ONE];
    let a = v.allowance(Mat4::IDENTITY, b);
    assert!(a > 0. && a < 0.005);
    let d = Mat4::from_translation(-Vec3::Z * 60.);
    assert!(v.allowance(d, b) > a * 15.);
    let scaled = d * Mat4::from_scale(Vec3::new(-3., 2., 1.));
    assert!(v.allowance(scaled, b) < v.allowance(d, b) * 0.4);
    let mut shear = scaled;
    shear.x_axis.y += 4.;
    assert!(v.allowance(shear, b) < v.allowance(scaled, b));
    assert!(v.allowance(Mat4::from_translation(Vec3::X * 35.), b) > 0.);
    assert_eq!(v.allowance(Mat4::from_translation(Vec3::Z * 2.5), b), 0.);
    assert_eq!(PoseView::new(eye, [1920, 1080], 0.)?.allowance(d, b), 0.);
    let high = PoseView::new(eye, [3840, 2160], 1.)?.allowance(d, b);
    assert!((high * 2. - v.allowance(d, b)).abs() < 1e-6);
    assert!(PoseView::new(eye, [0, 1], 1.).is_err());
    assert!(PoseView::new(eye, [1, 1], f32::NAN).is_err());
    Ok(())
}

#[test]
fn pose_lod_cone_bounds_rotation_shear_and_overflow() -> Result<()> {
    let eye = View {
        camera: Mat4::IDENTITY,
        vertical_fov: std::f32::consts::FRAC_PI_2,
        ..View::default()
    };
    let pose = PoseView::new(eye, [256, 256], 1.)?;
    let b = [-Vec3::ONE, Vec3::ONE];
    let far = Mat4::from_translation(Vec3::X * 33.);
    // Nearest point is 32 units away. A rigid transform must not
    // introduce a spurious sqrt(3) magnification from the three axes.
    let rotated = far * Mat4::from_rotation_x(0.6);
    let full = pose.allowance(rotated, b);
    assert!(full <= 0.25 && full > 0.24999);
    let mirror = rotated * Mat4::from_scale(Vec3::new(-1., 2., 1.));
    assert!((pose.allowance(mirror, b) * 2. - full).abs() < 1e-6);
    let mut shear = far;
    shear.y_axis.z = 2.;
    // Largest singular value of this shear is 1 + sqrt(2).
    let limit = pose.allowance(shear, b);
    assert!(limit > 0. && limit * (1. + 2f32.sqrt()) <= 0.25);
    assert_eq!(PoseView::new(eye, [256, 256], 0.)?.allowance(far, b), 0.);
    assert_eq!(
        pose.allowance(Mat4::from_translation(Vec3::X * f32::MAX), b),
        0.
    );
    assert_eq!(PoseView::new(eye, [1, 1], f32::MAX)?.allowance(far, b), 0.);
    Ok(())
}

#[test]
fn pose_lod_rejects_unordered_and_out_of_range_levels() -> Result<()> {
    let (v, t, mut levels) = surface();
    assert!(simplify_pose(&v, &t, 0.5).is_err());
    assert!(simplify_pose(&v, &t, f32::NAN).is_err());
    levels[1].error = levels[0].error;
    assert!(PoseSource::new(v, t, levels).is_err());
    let (v, t, mut levels) = surface();
    levels[0].indices[4] = 55;
    assert!(PoseSource::new(v, t, levels).is_err());
    let (v, t, mut levels) = surface();
    levels[1].indices.clear();
    assert!(PoseSource::new(v, t, levels).is_err());
    let (v, t, levels) = surface();
    let source = PoseSource::new(v, t, levels)?;
    assert_eq!(source.level_count(), 3);
    assert_eq!(
        [0., 0.09, 0.35, 0.36, 10.].map(|e| source.triangle_count(e)),
        [4, 2, 2, 1, 1]
    );
    Ok(())
}

fn path() -> pbr::RaySettings {
    pbr::RaySettings {
        mode: TransportMode::Path,
        bounces: 2,
        environment: [1.; 3],
        ..Default::default()
    }
}

#[test]
fn pose_lod_splits_and_rejoins_without_reusing_stale_camera_or_bounds() -> Result<()> {
    let Some((ctx, device)) = device()? else {
        return Ok(());
    };
    let (v, t, levels) = surface();
    let mesh = Mesh::with_pose_levels(&ctx, &v, &t, None, &levels)?;
    let (stream, upload) = Stream::from_evaluated_vertices(&ctx, &v)?;
    upload.wait()?;
    let chain = LodChain::new(&mesh).with_stream(&stream, None)?;
    let (atlas, upload) = pbr::Atlas::upload(&ctx, [])?;
    upload.wait()?;
    let materials = [pbr::Material {
        double_sided: true,
        diffuse_transmission: 0.4,
        ..Default::default()
    }];
    let instances = [(0., 0.), (2., -9.), (1., -32.), (-2., -36.)]
        .into_iter()
        .enumerate()
        .map(|(index, (x, z))| pbr::Instance {
            model: Mat4::from_translation(Vec3::new(x, 0., z)),
            material: 0,
            geometry: &chain,
            motion_id: 10 + index as u64,
        })
        .collect::<Vec<_>>();
    let mut scene = pbr::Scene {
        atlas: &atlas,
        materials: &materials,
        instances: &instances,
        msaa: Msaa::Off,
        max_error_pixels: 1.,
        max_transparent_layers: 1,
    };
    let mut renderer = Renderer3D::new(&ctx);
    let mut eye = View::default();
    let target = ctx.create_texture(64, 64)?;
    let draw = scene.render_rays(&mut renderer, &target, [64; 2], eye, path(), &[])?;
    assert_eq!(draw.stats.simplified, 3);
    draw.wait()?;
    let query = renderer.ray_scene().unwrap();
    assert_eq!(query.triangle_count(), 8);
    assert_eq!(query.mesh_count(), 3);
    assert!(renderer.can_render_ray_poses(eye));
    let mut moved = v;
    moved[4].position[0] = 0.05;
    stream.update_vertices(&moved)?.wait()?;
    let job = renderer.render_ray_poses(&target, eye, &[])?;
    assert_eq!(job.stats.simplified, 3);
    job.wait()?;
    assert_eq!(renderer.ray_scene().unwrap().triangle_count(), 8);
    eye.camera = Mat4::from_translation(-Vec3::Z * 45.);
    // All requested cuts are already live. Retarget just the two rows
    // that were using a finer BLAS, with no structural scene rebuild.
    assert!(renderer.can_render_ray_poses(eye));
    assert!(renderer.can_render_ray_poses(View::default()));
    let job = renderer.render_ray_poses(&target, eye, &[])?;
    assert_eq!(job.stats.simplified, 4);
    job.wait()?;
    let q = renderer.ray_scene().unwrap();
    assert_eq!(q.triangle_count(), 4);
    assert_eq!(q.stats().mesh_builds, 0);
    assert_eq!(q.stats().instance_writes, 2);
    scene
        .render_rays(&mut renderer, &target, [64; 2], eye, path(), &[])?
        .wait()?;
    assert_eq!(renderer.ray_scene().unwrap().triangle_count(), 4);
    for vertex in &mut moved {
        vertex.position[2] += 0.5;
    }
    stream.update_vertices(&moved)?.wait()?;
    assert!(!renderer.can_render_ray_poses(eye));
    eye = View::default();
    scene
        .render_rays(&mut renderer, &target, [64; 2], eye, path(), &[])?
        .wait()?;
    assert_eq!(renderer.ray_scene().unwrap().triangle_count(), 8);
    scene.max_error_pixels = 0.;
    let job = scene.render_rays(&mut renderer, &target, [64; 2], eye, path(), &[])?;
    assert_eq!(job.stats.simplified, 0);
    job.wait()?;
    assert_eq!(renderer.ray_scene().unwrap().triangle_count(), 16);
    let rgb = device.read_f32(renderer.ray_output().unwrap())?;
    assert!(rgb.iter().flatten().all(|f| f.is_finite()));
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn pose_lod_motion_survives_compound_placement_split() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let (mut verts, indices, levels) = surface();
    for v in &mut verts {
        v.position[0] = 0.36 * v.position[0] - 0.5;
        v.position[1] *= 0.36;
    }
    let mesh = Mesh::with_pose_levels(&ctx, &verts, &indices, None, &levels)?;
    let (left, upload) = Stream::from_lod_vertices(&mesh, &verts)?;
    upload.wait()?;
    for v in &mut verts {
        v.position[0] += 1.;
    }
    let (right, upload) = Stream::from_lod_vertices(&mesh, &verts)?;
    upload.wait()?;
    let chains = [
        LodChain::new(&mesh).with_stream(&left, None)?,
        LodChain::new(&mesh).with_stream(&right, None)?,
    ];
    let (atlas, upload) = pbr::Atlas::upload(&ctx, [])?;
    upload.wait()?;
    let mut renderer = Renderer3D::new(&ctx);
    let mut visibility = GpuVisibility::new(&d, [32; 2])?;
    visibility.enable_secondary_motion();
    let target = ctx.create_texture(32, 32)?;
    let mut last = [0.; 4];
    // Two streams use two physical placements. The last part detaches
    // after both placements move. Reprojection must use their old layout.
    for (step, offset) in [
        [0., 0., 0., 0.],
        [1., 1., -1., -1.],
        [1., 1., 0., 1.],
        [0., 0., 0., -1.],
    ]
    .into_iter()
    .enumerate()
    {
        let instances = std::array::from_fn::<_, 4, _>(|i| pbr::Instance {
            model: Mat4::from_translation(Vec3::new(
                offset[i] / 32.,
                if i < 2 { 0.5 } else { -0.5 },
                0.5,
            )),
            geometry: &chains[i % 2],
            material: 0,
            motion_id: i as u64 + 1,
        });
        let scene = pbr::Scene {
            atlas: &atlas,
            instances: &instances,
            materials: &[pbr::Material {
                double_sided: true,
                ..Default::default()
            }],
            msaa: Msaa::Off,
            max_error_pixels: 0.,
            max_transparent_layers: 1,
        };
        scene
            .render_rays(
                &mut renderer,
                &target,
                [32; 2],
                View::default(),
                path(),
                &[],
            )?
            .wait()?;
        let snapshot = renderer.ray_scene().unwrap();
        if step == 0 {
            assert_eq!(snapshot.stats().instance_writes, 2);
        }
        if step == 2 {
            // Rebuilding a conventional TLAS also initializes spare slots.
            assert_eq!(snapshot.stats().instance_writes, snapshot.capacity());
        }
        visibility.run(snapshot, PrimaryCamera::default())?.wait()?;
        let hits = d.read_f32(visibility.hits())?;
        for (i, pixel) in [8 * 32 + 8, 8 * 32 + 24, 24 * 32 + 8, 24 * 32 + 24]
            .into_iter()
            .enumerate()
        {
            assert_eq!(hits[3 * 1024 + pixel][3], 1.);
            assert_eq!(hits[1024 + pixel][0], i as f32);
            let velocity = hits[2 * 1024 + pixel];
            let expected = 0.5 * (last[i] - offset[i]);
            assert!(
                (velocity[0] - expected).abs() < 0.0001 && velocity[1].abs() < 0.0001,
                "step {step} part {i} expected {expected}, got {velocity:?}"
            );
        }
        last = offset;
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn pose_lod_redirects_grouped_placements_in_both_directions() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let (mut v, indices, _) = surface();
    v[4].position[2] = 0.04;
    let levels = [PoseLevel {
        indices: vec![0, 1, 2],
        error: 0.09,
    }];
    let mesh = Mesh::with_pose_levels(&ctx, &v, &indices, None, &levels)?;
    let (a, job) = Stream::from_lod_vertices(&mesh, &v)?;
    job.wait()?;
    for p in &mut v {
        p.position[1] *= -1.;
    }
    let (b, job) = Stream::from_lod_vertices(&mesh, &v)?;
    job.wait()?;
    let chains = [
        LodChain::new(&mesh).with_stream(&a, None)?,
        LodChain::new(&mesh).with_stream(&b, None)?,
    ];
    let (atlas, job) = pbr::Atlas::upload(&ctx, [])?;
    job.wait()?;
    let materials = [pbr::Material {
        double_sided: true,
        diffuse_transmission: 0.35,
        ..Default::default()
    }];
    let instances = std::array::from_fn::<_, 8, _>(|i| pbr::Instance {
        model: Mat4::from_translation(Vec3::new(
            if i % 4 < 2 { 0. } else { 2.5 },
            0.,
            if i < 4 { 0. } else { -35. },
        )),
        material: 0,
        geometry: &chains[i % 2],
        motion_id: i as u64 + 1,
    });
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &materials,
        instances: &instances,
        msaa: Msaa::Off,
        max_error_pixels: 1.,
        max_transparent_layers: 1,
    };
    let eye = View::default();
    let far = View {
        camera: Mat4::from_translation(-Vec3::Z * 55.),
        ..eye
    };
    let target = ctx.create_texture(64, 64)?;
    let mut renderer = Renderer3D::new(&ctx);
    let mut query = GpuQueries::new(&d, [2, 1])?;
    let rays = d.upload(
        [2, 2],
        &[
            [0.39, 0.54, 1., 0.],
            [0.39, -0.54, 1., 0.],
            [0., 0., -1., 2.],
            [0., 0., -1., 2.],
        ],
    )?;
    for (i, view) in [eye, far, eye].into_iter().enumerate() {
        let frame = if i == 0 {
            scene.render_rays(&mut renderer, &target, [64; 2], view, path(), &[])?
        } else {
            assert!(renderer.can_render_ray_poses(view));
            renderer.render_ray_poses(&target, view, &[])?
        };
        frame.wait()?;
        let snap = renderer.ray_scene().unwrap();
        assert_eq!(snap.triangle_count(), if i == 1 { 8 } else { 20 });
        let stats = snap.stats();
        if i == 0 {
            assert_eq!(stats.mesh_builds, 2);
        } else {
            assert_eq!(stats.mesh_builds + stats.mesh_refits, 0);
            assert_eq!(stats.instance_writes, 2);
            assert_eq!(stats.checked_instances, 4);
        }
        let _job = query.run(snap, &rays, 255)?;
        for h in &d.read_f32(query.texture())?[..2] {
            assert_eq!(h[3], 1.);
            if i == 1 {
                assert!((h[2] - 1.).abs() < 1e-5);
            } else {
                assert!(h[2] < 0.999);
            }
        }
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn pose_lod_secondary_rays_share_the_selected_offscreen_surface() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let (mut v, indices, _) = surface();
    v[4].position[2] = 0.04;
    let mesh = Mesh::with_pose_levels(
        &ctx,
        &v,
        &indices,
        None,
        &[PoseLevel {
            indices: vec![0, 1, 2],
            error: 0.09,
        }],
    )?;
    let (stream, job) = Stream::from_lod_vertices(&mesh, &v)?;
    job.wait()?;
    let chain = LodChain::new(&mesh).with_stream(&stream, None)?;
    let (atlas, job) = pbr::Atlas::upload(&ctx, [])?;
    job.wait()?;
    let instances = [Vec3::ZERO, Vec3::new(80., 0., -45.)].map(|p| pbr::Instance {
        model: Mat4::from_translation(p),
        material: 0,
        geometry: &chain,
        motion_id: if p == Vec3::ZERO { 1 } else { 2 },
    });
    let materials = [pbr::Material {
        double_sided: true,
        diffuse_transmission: 0.4,
        ..Default::default()
    }];
    let mut scene = pbr::Scene {
        atlas: &atlas,
        materials: &materials,
        instances: &instances,
        msaa: Msaa::Off,
        max_error_pixels: 1.,
        max_transparent_layers: 1,
    };
    let mut renderer = Renderer3D::new(&ctx);
    let target = ctx.create_texture(64, 64)?;
    // A primary ray at the detailed copy, a bounded light segment and
    // a ray reflected back towards the underside of the offscreen copy.
    let rays = d.upload(
        [3, 2],
        &[
            [0.12, 0.06, 3., 0.],
            [80.12, 0.06, -42., 0.],
            [80.12, 0.06, -48., 0.],
            [0., 0., -1., 6.],
            [0., 0., -1., 3.001],
            [0., 0., 1., 6.],
        ],
    )?;
    let mut query = GpuQueries::new(&d, [3, 1])?;
    for tolerance in [1., 0., 1.] {
        scene.max_error_pixels = tolerance;
        let frame = scene.render_rays(
            &mut renderer,
            &target,
            [64; 2],
            View::default(),
            path(),
            &[],
        )?;
        assert_eq!(frame.stats.simplified, usize::from(tolerance > 0.));
        frame.wait()?;
        let _job = query.run(renderer.ray_scene().unwrap(), &rays, 255)?;
        let hits = d.read_f32(query.texture())?;
        assert!(hits[..3].iter().all(|h| h[3] == 1.), "missing hit {hits:?}");
        assert!(hits[0][2] < 2.99);
        let shadow = hits[1][2];
        let reflection = hits[2][2];
        assert!((shadow + reflection - 6.).abs() < 1e-4);
        if tolerance > 0. {
            assert!((shadow - 3.).abs() < 1e-4);
        } else {
            assert!((shadow - hits[0][2]).abs() < 1e-4);
        }
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn pose_lod_compact_residency_restores_full_source_and_protects_materials() -> Result<()> {
    let Some((ctx, _)) = device()? else {
        return Ok(());
    };
    let (v, t, levels) = surface();
    let source = PoseSource::new(v, t, levels)?;
    let resident = source.upload(&ctx, 1.)?;
    assert_eq!(resident.source_vertices(), [0, 1, 2]);
    assert_eq!(resident.stream.vertex_count(), 3);
    assert!(!resident.covers(0.));
    assert!(resident.covers(0.36));
    let (atlas, job) = pbr::Atlas::upload(&ctx, [])?;
    job.wait()?;
    let mut renderer = Renderer3D::new(&ctx);
    let target = ctx.create_texture(64, 64)?;
    let near = View::default();
    let far = View {
        camera: Mat4::from_translation(-Vec3::Z * 50.),
        ..near
    };
    for cut in [&resident, &source.upload(&ctx, 0.)?] {
        let chain = LodChain::new(&cut.mesh).with_stream(&cut.stream, None)?;
        let instances = [pbr::Instance {
            model: Mat4::IDENTITY,
            material: 0,
            geometry: &chain,
            motion_id: 1,
        }];
        let full = cut.minimum_error() == 0.;
        for (eye, pixels, glass, expected) in [
            (near, 1., false, 4),
            (far, 1., false, 1),
            (far, 0., false, 4),
            (far, 1., true, 4),
        ] {
            let mats = [pbr::Material {
                transmission: if glass { 1. } else { 0. },
                ..Default::default()
            }];
            let scene = pbr::Scene {
                atlas: &atlas,
                materials: &mats,
                instances: &instances,
                msaa: Msaa::Off,
                max_error_pixels: pixels,
                max_transparent_layers: 1,
            };
            let result = scene.render_rays(&mut renderer, &target, [64; 2], eye, path(), &[]);
            if expected == 4 && !full {
                assert!(result.is_err(), "silently used a coarse mesh");
            } else {
                result?.wait()?;
                assert_eq!(renderer.ray_scene().unwrap().triangle_count(), expected);
            }
        }
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn pose_lod_compaction_keeps_static_hits_across_group_rebuilds() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let (mut v, t, levels) = surface();
    let mesh = Mesh::with_pose_levels(&ctx, &v, &t, None, &levels)?;
    let (first, job) = Stream::from_lod_vertices(&mesh, &v)?;
    job.wait()?;
    let (second, job) = Stream::from_lod_vertices(&mesh, &v)?;
    job.wait()?;
    let ground = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chains = [
        LodChain::new(&mesh).with_stream(&first, None)?,
        LodChain::new(&mesh).with_stream(&second, None)?,
        LodChain::new(&ground),
    ];
    let instances = [0usize, 1, 2, 3, 4].map(|i| pbr::Instance {
        geometry: &chains[if i == 4 { 2 } else { i % 2 }],
        model: Mat4::from_translation(if i == 4 {
            -Vec3::Z
        } else {
            Vec3::X * if i < 2 { 1.5 } else { -1.5 }
        }),
        material: 0,
        motion_id: i as u64 + 1,
    });
    let (atlas, job) = pbr::Atlas::upload(&ctx, [])?;
    job.wait()?;
    let materials = [pbr::Material::default()];
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &materials,
        instances: &instances,
        msaa: Msaa::Off,
        max_error_pixels: 1.,
        max_transparent_layers: 1,
    };
    let target = ctx.create_texture(64, 64)?;
    let mut renderer = Renderer3D::new(&ctx);
    let mut queries = GpuQueries::new(&d, [1, 1])?;
    let rays = d.upload([1, 2], &[[0.4, 0., 0., 0.], [0., 0., -1., 2.]])?;
    let eye = View::default();
    let far = View {
        camera: Mat4::from_translation(-Vec3::Z * 65.),
        ..eye
    };
    for step in 0..5 {
        let view = if step == 3 { far } else { eye };
        if matches!(step, 1 | 2) {
            v[4].position[0] += 0.02;
            first.update_vertices(&v)?.wait()?;
            renderer.render_ray_poses(&target, view, &[])?.wait()?;
        } else {
            scene
                .render_rays(&mut renderer, &target, [64; 2], view, path(), &[])?
                .wait()?;
        }
        let snap = renderer.ray_scene().unwrap();
        let stats = snap.stats();
        assert_eq!(snap.triangle_count(), if step == 3 { 6 } else { 18 });
        if step == 0 {
            assert_eq!(stats.mesh_builds, 2);
        } else if step <= 2 {
            assert_eq!(stats.mesh_refits, 1);
            assert!(stats.instance_writes <= usize::from(step == 1));
        } else {
            assert_eq!(
                stats.mesh_builds, 1,
                "static geometry was rebuilt on LOD change"
            );
        }
        let _job = queries.run(snap, &rays, 255)?;
        let result = d.read_f32(queries.texture())?;
        assert_eq!((result[0][2], result[0][3]), (1., 1.));
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn pose_lod_overlapping_sibling_redirects_and_wakes_before_tracing() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let (mut v, t, _) = surface();
    let fixed = Mesh::new(&ctx, &v, &[0, 1, 2])?;
    let (a, upload) = Stream::from_lod_vertices(&fixed, &v)?;
    upload.wait()?;
    v[4].position[2] = 0.04;
    let variable = Mesh::with_pose_levels(
        &ctx,
        &v,
        &t,
        None,
        &[PoseLevel {
            indices: vec![0, 1, 2],
            error: 0.09,
        }],
    )?;
    let (b, upload) = Stream::from_lod_vertices(&variable, &v)?;
    upload.wait()?;
    let chains = [
        LodChain::new(&fixed).with_stream(&a, None)?,
        LodChain::new(&variable).with_stream(&b, None)?,
    ];
    let instances = std::array::from_fn::<_, 8, _>(|i| pbr::Instance {
        model: Mat4::from_translation(Vec3::new(
            if i % 4 < 2 { 0. } else { 2.5 },
            0.,
            if i < 4 { 0. } else { -35. },
        )),
        geometry: &chains[i % 2],
        material: 0,
        motion_id: i as u64 + 1,
    });
    let (atlas, upload) = pbr::Atlas::upload(&ctx, [])?;
    upload.wait()?;
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &[pbr::Material {
            double_sided: true,
            ..Default::default()
        }],
        instances: &instances,
        msaa: Msaa::Off,
        max_error_pixels: 1.,
        max_transparent_layers: 1,
    };
    let eye = View::default();
    let far = View {
        camera: Mat4::from_translation(-Vec3::Z * 55.),
        ..eye
    };
    let mut renderer = Renderer3D::new(&ctx);
    let target = ctx.create_texture(64, 64)?;
    let mut query = GpuQueries::new(&d, [1, 1])?;
    let rays = d.upload([1, 2], &[[0.32, 0., 1., 0.], [0., 0., -1., 2.]])?;
    for (step, view) in [eye, far, far, eye].into_iter().enumerate() {
        if step == 0 {
            scene
                .render_rays(&mut renderer, &target, [64; 2], view, path(), &[])?
                .wait()?;
        } else {
            if step == 2 {
                // Both near instances have left this cut. Stop the producer
                // before zooming back in, so a missed refit cannot self-heal.
                v[4].position[0] = 0.32;
                b.update_vertices(&v)?.wait()?;
            }
            assert!(renderer.can_render_ray_poses(view));
            renderer.render_ray_poses(&target, view, &[])?.wait()?;
        }
        let snap = renderer.ray_scene().unwrap();
        let stats = snap.stats();
        assert_eq!(snap.triangle_count(), [14, 8, 8, 14][step]);
        assert_eq!(stats.mesh_builds + stats.mesh_refits, [2, 0, 1, 1][step]);
        assert_eq!(stats.instance_writes, [4, 2, 0, 2][step]);
        let _job = query.run(snap, &rays, 255)?;
        let hit = d.read_f32(query.texture())?[0];
        assert_eq!(hit[3], 1.);
        let expected = [0.9856, 1., 1., 0.96][step];
        assert!((hit[2] - expected).abs() < 1e-5, "step {step} hit {hit:?}");
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn pose_lod_compound_tail_keeps_same_cut_camera_resident() -> Result<()> {
    let Some((ctx, _)) = device()? else {
        return Ok(());
    };
    let (v, t, levels) = surface();
    let trunk = Mesh::new(&ctx, &v, &t)?;
    let leaves = Mesh::with_pose_levels(&ctx, &v, &t, None, &levels)?;
    let (a, u) = Stream::from_lod_vertices(&trunk, &v)?;
    u.wait()?;
    let (b, u) = Stream::from_lod_vertices(&leaves, &v)?;
    u.wait()?;
    let chains = [
        LodChain::new(&trunk).with_stream(&a, None)?,
        LodChain::new(&leaves).with_stream(&b, None)?,
    ];
    let instances = std::array::from_fn::<_, 4, _>(|i| pbr::Instance {
        model: Mat4::from_translation(Vec3::X * (i / 2) as f32),
        geometry: &chains[i % 2],
        material: 0,
        motion_id: i as u64 + 1,
    });
    let (atlas, u) = pbr::Atlas::upload(&ctx, [])?;
    u.wait()?;
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &[pbr::Material::default()],
        instances: &instances,
        msaa: Msaa::Off,
        max_error_pixels: 1.,
        max_transparent_layers: 1,
    };
    let eye = View::default();
    let mut renderer = Renderer3D::new(&ctx);
    let target = ctx.create_texture(64, 64)?;
    scene
        .render_rays(&mut renderer, &target, [64; 2], eye, path(), &[])?
        .wait()?;
    assert_eq!(renderer.ray_scene().unwrap().stats().mesh_builds, 1);
    let moved = View {
        camera: Mat4::from_translation(Vec3::X * 0.001),
        ..eye
    };
    assert!(renderer.can_render_ray_poses(moved));
    renderer.render_ray_poses(&target, moved, &[])?.wait()?;
    assert_eq!(renderer.ray_scene().unwrap().stats().checked_instances, 0);
    let far = View {
        camera: Mat4::from_translation(-Vec3::Z * 55.),
        ..eye
    };
    assert!(!renderer.can_render_ray_poses(far));
    scene
        .render_rays(&mut renderer, &target, [64; 2], far, path(), &[])?
        .wait()?;
    assert_eq!(renderer.ray_scene().unwrap().triangle_count(), 10);
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn pose_lod_original_only_keeps_camera_resident_with_positive_tolerance() -> Result<()> {
    let Some((ctx, _)) = device()? else {
        return Ok(());
    };
    let (v, t, _) = surface();
    let source = PoseSource::new(v, t, vec![])?;
    let packet = source.upload(&ctx, 0.)?;
    let chain = LodChain::new(&packet.mesh).with_stream(&packet.stream, None)?;
    let (atlas, upload) = pbr::Atlas::upload(&ctx, [])?;
    upload.wait()?;
    let target = ctx.create_texture(64, 64)?;
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &[pbr::Material::default()],
        instances: &[pbr::Instance {
            model: Mat4::from_translation(Vec3::NEG_Z * 55.),
            geometry: &chain,
            material: 0,
            motion_id: 1,
        }],
        msaa: Msaa::Off,
        max_error_pixels: 1.,
        max_transparent_layers: 1,
    };
    let mut renderer = Renderer3D::new(&ctx);
    scene
        .render_rays(
            &mut renderer,
            &target,
            [64; 2],
            View::default(),
            path(),
            &[],
        )?
        .wait()?;
    assert_eq!(renderer.ray_scene().unwrap().triangle_count(), 4);
    let moved = View {
        vertical_fov: 0.42,
        ..View::default()
    };
    assert!(renderer.can_render_ray_poses(moved));
    renderer.render_ray_poses(&target, moved, &[])?.wait()?;
    assert_eq!(renderer.ray_scene().unwrap().stats().checked_instances, 0);
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn pose_lod_independent_uses_both_cuts_and_keeps_film_exact() -> Result<()> {
    let Some((ctx, _)) = device()? else {
        return Ok(());
    };
    let (v, t, levels) = surface();
    let source = PoseSource::new(v, t, levels)?;
    let packet = source.upload(&ctx, 0.)?;
    let chain = LodChain::new(&packet.mesh).with_stream(&packet.stream, None)?;
    let (atlas, upload) = pbr::Atlas::upload(&ctx, [])?;
    upload.wait()?;
    let target = ctx.create_texture(64, 64)?;
    let placements = [0., -55.].map(|z| pbr::Instance {
        model: Mat4::from_translation(Vec3::Z * z),
        geometry: &chain,
        material: 0,
        motion_id: if z == 0. { 1 } else { 2 },
    });
    let mut scene = pbr::Scene {
        atlas: &atlas,
        materials: &[pbr::Material::default()],
        instances: &placements,
        msaa: Msaa::Off,
        max_error_pixels: 1.,
        max_transparent_layers: 1,
    };
    let mut renderer = Renderer3D::new(&ctx);
    let near = View::default();
    let far = View {
        camera: Mat4::from_translation(-Vec3::Z * 55.),
        ..near
    };
    scene
        .render_rays(&mut renderer, &target, [64; 2], near, path(), &[])?
        .wait()?;
    assert_eq!(renderer.ray_scene().unwrap().triangle_count(), 5);
    for (view, expected) in [(far, 2), (near, 5)] {
        assert!(renderer.can_render_ray_poses(view));
        renderer.render_ray_poses(&target, view, &[])?.wait()?;
        let snap = renderer.ray_scene().unwrap();
        assert_eq!(snap.triangle_count(), expected);
        assert_eq!(snap.stats().checked_instances, 1);
        assert_eq!(snap.stats().mesh_builds, 0);
    }
    scene.max_error_pixels = 0.;
    scene
        .render_rays(&mut renderer, &target, [64; 2], near, path(), &[])?
        .wait()?;
    assert_eq!(renderer.ray_scene().unwrap().triangle_count(), 8);
    Ok(())
}
