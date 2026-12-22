//! Rasterization and ray queries must agree across edits and queue ordering.
use super::*;

#[test]
fn first_raster_or_query_use_consumes_one_indexed_upload_and_preserves_both_views() -> Result<()> {
    use tileink::scene3d::{Msaa, Renderer3D, View, pbr};
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let (atlas, upload) = pbr::Atlas::upload(&ctx, [])?;
    upload.wait()?;
    let mut renderer = Renderer3D::new(&ctx);
    let dst = ctx.create_texture(64, 64)?;
    let mut queries = GpuQueries::new(&d, [2, 1])?;
    let rays = d.upload(
        [2, 2],
        &[
            [1., 0., 3., 0.],
            [-1., 0., 3., 0.],
            [0., 0., -1., 10.],
            [0., 0., -1., 10.],
        ],
    )?;
    let mut baseline = None;
    for (query_first, streamed) in [(false, false), (true, false), (false, true), (true, true)] {
        let attributes = [pbr::Attributes::default(); 4];
        let mesh = if streamed {
            Mesh::streamed(&ctx, &vertices(), QUAD, &attributes, 0)?
        } else {
            Mesh::with_attributes(&ctx, &vertices(), QUAD, &attributes)?
        };
        let geometry = LodChain::new(&mesh);
        let items = [pbr::Instance {
            geometry: &geometry,
            motion_id: u64::MAX - 1,
            model: Mat4::from_translation(Vec3::Z * 0.5),
            material: 0,
        }];
        let scene = pbr::Scene {
            atlas: &atlas,
            materials: &[pbr::Material::default()],
            instances: &items,
            msaa: Msaa::Off,
            max_error_pixels: 0.,
            max_transparent_layers: 1,
        };
        let mut cache = QueryCache::new(&d);
        let view = scene.queries(&mut cache, |_| QueryFlags::default())?;
        assert_eq!(view.instance_id(1), Some(u64::MAX - 1));
        if query_first {
            let _job = queries.run(view, &rays, 255)?;
        }
        let frame = scene.render(
            &mut renderer,
            &dst,
            [64, 64],
            View::default(),
            pbr::Scenery::default(),
        )?;
        if !query_first {
            let _job = queries.run(view, &rays, 255)?;
        }
        frame.wait()?;
        let view = scene.queries(&mut cache, |_| QueryFlags::default())?;
        assert_eq!(view.mesh_count(), 1);
        let values = d.read_f32(queries.texture())?;
        assert_eq!(values[0], [1., 1., 2.5, 1.]);
        assert_eq!(values[1], [1., 2., 2.5, 1.]);
        assert_eq!(values[2], [0., 0., 1., 0.]);
        let pixels = dst.readback()?.readback()?.pixels;
        assert!(pixels.iter().any(|&x| x != 0));
        if let Some(first) = baseline.as_ref() {
            assert_eq!(first, &pixels);
        }
        baseline = Some(pixels);
    }
    Ok(())
}

#[test]
fn resident_rigid_frames_match_full_submissions_after_scene_reordering() -> Result<()> {
    use tileink::scene3d::{Msaa, Renderer3D, View, pbr};
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let (atlas, upload) = pbr::Atlas::upload(&ctx, [])?;
    upload.wait()?;
    // The two meshes use different vertex and index ranges of the same page.
    let quad = Mesh::new(&ctx, &vertices(), QUAD)?;
    let mut corners = vertices();
    corners[3].position[0] = 0.;
    let triangle = Mesh::new(&ctx, &corners, &[0, 1, 3])?;
    let quad = LodChain::new(&quad);
    let triangle = LodChain::new(&triangle);
    let materials =
        [[1., 0.12, 0.02], [0.02, 0.8, 0.18], [0.02, 0.23, 1.]].map(|emissive| pbr::Material {
            emissive,
            emissive_strength: 1.,
            color: [0., 0., 0., 1.],
            specular: 0.,
            metallic: 0.,
            ..Default::default()
        });
    let size = [288, 144];
    let target = ctx.create_texture(size[0], size[1])?;
    let view = View::default();
    let at = |x, y, angle| {
        Mat4::from_translation(Vec3::new(x, y, 0.))
            * Mat4::from_rotation_z(angle)
            * Mat4::from_scale(Vec3::new(0.18, 0.18, 1.))
    };
    for mode in [TransportMode::Path, TransportMode::Hybrid] {
        let mut renderer = Renderer3D::new(&ctx);
        let settings = pbr::RaySettings {
            mode,
            single_frame: true,
            bounces: 0,
            environment: [0.; 3],
            ..Default::default()
        };
        let mut instances = [0, 1, 2].map(|i| pbr::Instance {
            motion_id: [88, 37, 103][i],
            geometry: if i == 2 { &triangle } else { &quad },
            material: i,
            model: at((i as f32 - 1.) * 2., 0., 0.),
        });
        let draw = |r: &mut Renderer3D, instances: &[pbr::Instance<'_>]| {
            pbr::Scene {
                atlas: &atlas,
                materials: &materials,
                instances,
                msaa: Msaa::Off,
                max_error_pixels: 0.,
                max_transparent_layers: 1,
            }
            .render_rays(r, &target, size, view, settings, &[])
        };
        assert!(
            renderer
                .render_ray_transforms(&target, view, &[], &[])
                .is_err()
        );
        draw(&mut renderer, &instances)?.wait()?;
        let initial = target.readback()?.readback()?.pixels;
        instances.swap(0, 2);
        draw(&mut renderer, &instances)?.wait()?;
        assert_eq!(renderer.ray_scene().unwrap().instance_id(1), Some(88));
        let a = at(-1.95, 0.49, -0.24);
        let b = at(1.95, -0.51, 0.28);
        for invalid in [
            [(2, a), (2, b)],
            [(2, a), (3, b)],
            [(2, a), (0, Mat4::ZERO)],
        ] {
            assert!(
                renderer
                    .render_ray_transforms(&target, view, &[], &invalid)
                    .is_err()
            );
        }
        renderer
            .render_ray_transforms(&target, view, &[], &[(0, b), (2, a)])?
            .wait()?;
        let stats = renderer.ray_scene().unwrap().stats();
        assert_eq!(
            (
                stats.checked_instances,
                stats.instance_writes,
                stats.mesh_builds
            ),
            (2, 2, 0)
        );
        assert_eq!(stats.upload_bytes, 16 + 2 * 52);
        let actual = target.readback()?.readback()?.pixels;
        assert_ne!(actual, initial);
        let linear = d.read_f32(renderer.ray_output().unwrap())?;
        for i in 0..3 {
            assert!(linear.iter().any(|p| p[i] > 0.75 && p[(i + 1) % 3] < 0.3));
        }
        renderer
            .render_ray_transforms(&target, view, &[], &[(2, a)])?
            .wait()?;
        assert_eq!(renderer.ray_scene().unwrap().stats().upload_bytes, 0);
        assert_eq!(target.readback()?.readback()?.pixels, actual);
        instances[2].model = a;
        instances[0].model = b;
        draw(&mut Renderer3D::new(&ctx), &instances)?.wait()?;
        let expected = target.readback()?.readback()?.pixels;
        assert!(
            actual == expected,
            "different {mode:?} output after rigid edits"
        );
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn changing_mesh_set_reuses_existing_blas_and_preserves_host_ids() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let meshes = [
        Mesh::new(&ctx, &vertices(), QUAD)?,
        Mesh::new(&ctx, &vertices(), &[2, 3, 0])?,
        Mesh::new(&ctx, &vertices(), &[0, 1, 2])?,
    ];
    let chains = meshes.each_ref().map(LodChain::new);
    let tex = ctx.create_texture(1, 1)?;
    let mut scene = Scene3D::new(&ctx);
    let mut cache = QueryCache::new(&d);
    let rays = d.upload(
        [2, 2],
        &[
            [1., 0., 0., 0.],
            [-1., 0., 0., 0.],
            [0., 0., 1., 9.],
            [0., 0., 1., 9.],
        ],
    )?;
    let mut queries = GpuQueries::new(&d, [2, 1])?;
    let policy = |_| QueryFlags::default();
    scene.set(91, layer(&chains[0], &tex, 4.))?;
    let _first = queries.run(scene.queries(&mut cache, policy)?, &rays, 255)?;
    scene.set(45, layer(&chains[1], &tex, 2.))?;
    scene.set(12, layer(&chains[2], &tex, 1.))?;
    let view = scene.queries(&mut cache, policy)?;
    assert_eq!(view.mesh_count(), 3);
    let _second = queries.run(view, &rays, 255)?;
    let hits = d.read_f32(queries.texture())?;
    assert_eq!(&hits[0][1..], &[1., 1., 1.]);
    assert_eq!(&hits[1][1..], &[1., 2., 1.]);
    assert_eq!(view.instance_id(hits[0][0] as u32), Some(12));
    assert_eq!(view.instance_id(hits[1][0] as u32), Some(45));
    assert!(scene.remove(12));
    let view = scene.queries(&mut cache, |id| QueryFlags {
        mask: u8::from(id != 45),
        endpoints: false,
    })?;
    assert_eq!(view.instance_id(1), Some(91));
    let _last = queries.run(view, &rays, 255)?;
    assert_eq!(d.read_f32(queries.texture())?[0], [1., 1., 4., 1.]);
    Ok(())
}

#[test]
fn material_only_edits_and_policy_changes_preserve_valid_queries() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let mut scene = layers(&ctx, &chain, &tex, &[0.5, -2.])?;
    let mut cache = QueryCache::new(&d);
    let mut sampler = GpuVisibility::new(&d, [8, 8])?;
    let calls = std::cell::Cell::new(0usize);
    let policy = |id| {
        calls.set(calls.get() + 1);
        flag(id)
    };
    sampler
        .run(scene.queries(&mut cache, policy)?, PrimaryCamera::default())?
        .wait()?;
    scene.set(
        0,
        SceneInstance {
            tint: [0.5; 4],
            ..layer(&chain, &tex, 0.5)
        },
    )?;
    assert!(
        scene
            .queries(&mut cache, |_| QueryFlags {
                mask: 0,
                endpoints: false
            })
            .is_err()
    );
    sampler
        .run(scene.queries(&mut cache, policy)?, PrimaryCamera::default())?
        .wait()?;
    assert!(
        d.read_f32(sampler.hits())?[3 * 64..]
            .iter()
            .any(|v| v[3] > 0.)
    );
    let view = scene.queries(&mut cache, |id| QueryFlags {
        mask: 2,
        ..policy(id)
    })?;
    sampler.run(view, PrimaryCamera::default())?.wait()?;
    let view = scene.queries(&mut cache, |_| QueryFlags {
        mask: 2,
        endpoints: false,
    })?;
    sampler.run(view, PrimaryCamera::default())?.wait()?;
    assert_eq!(calls.get(), 6);
    Ok(())
}

#[test]
fn sparse_moves_update_one_tlas_and_preserve_inflight_hits() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let image = ctx.create_texture(1, 1)?;
    let mut source = layers(&ctx, &chain, &image, &[7.; 64])?;
    let mut cache = QueryCache::new(&d);
    let rays = d.upload([1, 2], &[[1., 0., 0., 0.], [0., 0., 1., 10.]])?;
    let mut pending = Vec::new();
    let mut first_top = None;
    cache.policy.tlas.mode = TlasMode::Standard;
    cache.policy.max_refits = 3;
    for i in 0..10 {
        source.set(7, layer(&chain, &image, 1. + i as f32 * 0.25))?;
        let v = source.queries(&mut cache, flag)?;
        let stats = v.stats();
        assert_eq!(stats.instance_writes, if i == 0 { v.capacity() } else { 1 });
        assert_eq!(stats.mesh_builds, usize::from(i == 0));
        if i > 0 {
            assert!(stats.scratch_reused);
            assert!(stats.top_reused);
            assert!(stats.upload_bytes < 256);
        }
        let bytes = v.acceleration_bytes().top;
        assert_eq!(*first_top.get_or_insert(bytes), bytes);
        let mut q = GpuQueries::new(&d, [1, 1])?;
        let job = q.run(v, &rays, 255)?;
        pending.push((job, q));
    }
    // Read in reverse order to catch overwrites before the previous query.
    for (i, (job, q)) in pending.into_iter().enumerate().rev() {
        job.wait()?;
        assert_eq!(
            d.read_f32(q.texture())?[0],
            [8., 1., 1. + i as f32 * 0.25, 1.]
        );
    }
    let view = source.queries(&mut cache, flag)?;
    assert_eq!(view.stats().upload_bytes, 0);
    assert_eq!(view.stats().update, Update::Unchanged);
    Ok(())
}

#[test]
fn sparse_transform_packet_survives_a_rejected_dispatch_and_a_rebuild() -> Result<()> {
    const N: usize = 259;
    let Some((ctx, device)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let mut cache = QueryCache::new(&device);
    cache.policy.min_capacity = N + 11;
    cache.policy.max_refits = 1;
    let mut source = Scene3D::new(&ctx);
    let model = |i: usize, z| Mat4::from_translation(Vec3::new(i as f32 * 12., 0., z));
    let item = |i, z| SceneInstance {
        model: model(i, z),
        ..layer(&chain, &tex, z)
    };
    let flags = |id: u64| QueryFlags {
        mask: 1 << (id % 2),
        endpoints: false,
    };
    let mut probes = Vec::new();
    for i in 0..N {
        source.set(i as u64, item(i, 6.))?;
        probes.push([i as f32 * 12. + 1., 0., 0., 0.]);
    }
    probes.extend([[0., 0., 1., 10.]; N]);
    let rays = device.upload([N as u32, 2], &probes)?;
    let mut query = GpuQueries::new(&device, [N as u32, 1])?;
    query
        .run(source.queries(&mut cache, flags)?, &rays, 3)?
        .wait()?;
    // 87 noncontiguous edits cross the 64-lane group boundary. A no-op
    // participates in validation but does not generate a GPU write.
    for (depth, expected) in [(2., Update::Refit), (4., Update::Rebuild)] {
        let mut edits = vec![(1, model(1, 6.))];
        for i in (0..N).step_by(3).rev() {
            source.set(i as u64, item(i, depth))?;
            edits.push((i, model(i, depth)));
        }
        let count = edits.len() - 1;
        let snapshot = cache.edit_transforms(edits)?;
        let stats = snapshot.stats();
        assert_eq!(stats.checked_instances, count + 1);
        assert_eq!(stats.update, expected);
        assert_eq!(stats.instance_writes, count);
        assert_eq!(stats.upload_bytes, 16 + 52 * count);
        assert!(query.run(snapshot, &tex, 3).is_err());
        assert!(cache.edit_transforms([(1, model(1, 1.))]).is_err());
        // Reacquiring the pending snapshot with matching host data must
        // keep its upload intact. A second dispatch does not apply it again.
        let snapshot = source.queries(&mut cache, flags)?;
        for mask in [3, 1] {
            query.run(snapshot, &rays, mask)?.wait()?;
            let hits = device.read_f32(query.texture())?;
            for (i, hit) in hits[..N].iter().enumerate() {
                if mask == 1 && i % 2 == 1 {
                    assert_eq!(*hit, [0.; 4]);
                } else {
                    let z = if i % 3 == 0 { depth } else { 6. };
                    assert_eq!(*hit, [(i + 1) as f32, 1., z, 1.]);
                }
            }
        }
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn compacted_mesh_survives_scene_changes_and_library_eviction() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let indices = QUAD.repeat(1024);
    let mesh = Mesh::new(&ctx, &vertices(), &indices)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let scene = layers(&ctx, &chain, &tex, &[1.])?;
    let mut first = QueryCache::new(&d);
    if d.supports_partitioned_queries() {
        first.policy.tlas.mode = TlasMode::Partitioned;
    }
    let mut second = QueryCache::new(&d);
    let mut q = GpuQueries::new(&d, [1, 1])?;
    let rays = d.upload([1, 2], &[[1., 0., 0., 0.], [0., 0., 1., 10.]])?;
    q.run(scene.queries(&mut first, flag)?, &rays, 255)?
        .wait()?;
    let before = d.read_f32(q.texture())?[0];
    let saving = first.compact_static()?;
    let view = scene.queries(&mut first, flag)?;
    q.run(view, &rays, 255)?.wait()?;
    let after = d.read_f32(q.texture())?[0];
    assert_eq!(
        [before[0], before[2], before[3]],
        [after[0], after[2], after[3]]
    );
    eprintln!("BLAS compaction saved {saving} bytes");
    drop(first);
    let v = scene.queries(&mut second, flag)?;
    assert_eq!(v.stats().mesh_builds, 0);
    d.set_geometry_cache_budget(0);
    q.run(v, &rays, 255)?.wait()?;
    assert_eq!(d.read_f32(q.texture())?[0][2], 1.);
    let mut third = QueryCache::new(&d);
    assert_eq!(scene.queries(&mut third, flag)?.stats().mesh_builds, 1);
    Ok(())
}

#[cfg(feature = "dx12")]
#[test]
fn pose_batch_keeps_shared_and_independent_blas_inputs_current() -> Result<()> {
    use tileink::scene3d::deform::Stream;
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let at = |z| {
        vertices().map(|mut v| {
            v.position[2] = z;
            v
        })
    };
    let base = vertices();
    let mesh = Mesh::new(&ctx, &base, QUAD)?;
    let other = Mesh::new(&ctx, &base, &[0, 1, 3, 1, 2, 3])?;
    let (thin, _a) = Stream::from_evaluated_vertices(&ctx, &base)?;
    let (full, _b) = Stream::from_vertices(&ctx, &base)?;
    let chains = [
        LodChain::new(&mesh).with_stream(&thin, None)?,
        LodChain::new(&mesh).with_stream(&full, None)?,
        LodChain::new(&other).with_stream(&thin, None)?,
    ];
    let tex = ctx.create_texture(1, 1)?;
    let mut scene = Scene3D::new(&ctx);
    let mut rays = Vec::new();
    for (i, chain) in chains.iter().enumerate() {
        let x = i as f32 * 12.;
        let mut instance = layer(chain, &tex, 1.);
        instance.model.w_axis.x = x;
        scene.set(i as u64, instance)?;
        rays.push([x + 1., 0., 0., 0.]);
    }
    rays.extend([[0., 0., 1., 10.]; 3]);
    let rays = d.upload([3, 2], &rays)?;
    let mut cache = QueryCache::new(&d);
    let mut query = GpuQueries::new(&d, [3, 1])?;
    // Two different index buffers share one position stream. Queue both
    // strides together, then update each in isolation and finally neither.
    let mut last = [0., 0.];
    for next in [[0., 0.], [1., 2.], [1., 3.], [4., 3.], [4., 3.]] {
        let _thin = (next[0] != last[0])
            .then(|| thin.update_vertices(&at(next[0])))
            .transpose()?;
        let _full = (next[1] != last[1])
            .then(|| full.update_vertices(&at(next[1])))
            .transpose()?;
        let view = scene.queries(&mut cache, flag)?;
        let _job = query.run(view, &rays, 255)?;
        let hits = d.read_f32(query.texture())?;
        for (hit, dz) in hits.iter().zip([next[0], next[1], next[0]]) {
            assert_eq!(hit[3], 1.);
            assert_eq!(hit[2], 1. + dz);
        }
        last = next;
    }
    ctx.check_validation()?;
    Ok(())
}

#[cfg(feature = "vulkan")]
#[test]
fn vulkan_pose_uploads_bypass_atlas_after_the_initial_build() -> Result<()> {
    use tileink::scene3d::deform::Stream;
    let Some((mut ctx, _)) = device()? else {
        return Ok(());
    };
    if !ctx.capabilities().gpu_timestamps {
        return Ok(());
    }
    ctx.set_pass_profiling(true)?;
    let d = SamplingDevice::new(&ctx);
    let rays = d.upload([1, 2], &[[1., 0., 0., 0.], [0., 0., 1., 10.]])?;
    let mut query = GpuQueries::new(&d, [1, 1])?;
    let tex = ctx.create_texture(1, 1)?;
    for compact in [true, false] {
        // The quad straddles two 256-vertex rows, including a partial last row.
        let mut data = vec![vertices()[0]; 254];
        data.extend(vertices());
        let mesh = Mesh::new(
            &ctx,
            &data,
            &QUAD.iter().map(|i| i + 254).collect::<Vec<_>>(),
        )?;
        let (stream, _upload) = if compact {
            Stream::from_evaluated_vertices(&ctx, &data)?
        } else {
            Stream::from_vertices(&ctx, &data)?
        };
        let chain = LodChain::new(&mesh).with_stream(&stream, None)?;
        let mut scene = layers(&ctx, &chain, &tex, &[1., 6.])?;
        let mut cache = QueryCache::new(&d);
        for (z, offset, writes) in [(1., 0., 1), (2., 0., 0), (2., 1., 0)] {
            scene.set(0, layer(&chain, &tex, z))?;
            let _update = if offset > 0. {
                for v in &mut data {
                    v.position[2] = offset;
                }
                Some(stream.update_vertices(&data)?)
            } else {
                None
            };
            let view = scene.queries(&mut cache, flag)?;
            let profile = query
                .run(view, &rays, 255)?
                .wait_with_gpu_profile()?
                .expect("query profile");
            assert_eq!(
                profile
                    .passes
                    .iter()
                    .filter(|p| p.name == "scene_pose")
                    .count(),
                writes
            );
            assert_eq!(d.read_f32(query.texture())?[0][2], z + offset);
        }
    }
    Ok(())
}

#[test]
fn posed_blas_tracks_morph_and_joint_poses_without_rest_pose_aliases() -> Result<()> {
    use tileink::scene3d::{
        deform::{Deformer, Influence, MorphDelta, Pose},
        pbr::Attributes,
    };
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let vertices = vertices();
    let mesh = Mesh::new(&ctx, &vertices, QUAD)?;
    let tex = ctx.create_texture(1, 1)?;
    let (driver, upload) = Deformer::upload(
        &ctx,
        &vertices,
        &[Attributes {
            tangent: [1., 0., 0., -1.],
            ..Default::default()
        }; 4],
        &[Influence {
            joints: [0; 4],
            weights: [1., 0., 0., 0.],
        }; 4],
        &[MorphDelta {
            position: [0., 0., 1.],
            ..Default::default()
        }; 4],
    )?;
    upload.wait()?;
    let stream = driver.stream()?;
    let chain = LodChain::new(&mesh).with_stream(&stream, None)?;
    let rest = LodChain::new(&mesh);
    let mut scene = layers(&ctx, &chain, &tex, &[1.])?;
    scene.set(1, layer(&rest, &tex, 6.))?;
    let mut cache = QueryCache::new(&d);
    cache.policy.max_refits = 2;
    let rays = d.upload([1, 2], &[[1., 0., 0., 0.], [0., 0., 1., 10.]])?;
    let mut q = GpuQueries::new(&d, [1, 1])?;
    assert!(scene.queries(&mut cache, flag).is_err());
    for i in 0..5 {
        let k = i as f32 * 0.25;
        let pose = Pose {
            joints: vec![Mat4::from_translation(Vec3::Z * k)],
            inverse_mesh: Mat4::IDENTITY,
            inverse_bind: vec![Mat4::IDENTITY],
            weights: vec![k],
        };
        let _deform = driver.evaluate(&pose, &stream)?;
        // Membership changes in the same frame must not hide pose bounds updates.
        if i == 2 {
            scene.set(10, layer(&rest, &tex, 7.))?;
        }
        let view = scene.queries(&mut cache, flag)?;
        assert_eq!(view.mesh_count(), 2);
        assert_eq!(view.tlas_mode(), TlasMode::Standard);
        assert_eq!(view.stats().mesh_refits, usize::from(i != 0 && i != 3));
        if i == 2 {
            assert!(view.stats().instance_writes >= 2);
        } else if i != 0 {
            // Deformation keeps the same BLAS address, even on the age
            // rebuild at i == 3. The instance row stays resident too.
            assert_eq!(view.stats().instance_writes, 0);
            assert_eq!(view.stats().upload_bytes, 0);
        }
        let _submit = q.run(view, &rays, 255)?;
        assert_eq!(d.read_f32(q.texture())?[0], [1., 1., 1. + 2. * k, 1.]);
    }
    // A normal-mapped mesh needs the full 48-byte stream even when the
    // acceleration structure itself only consumes the position.
    let mut result = vertices;
    let mut attrs = [Attributes::default(); 4];
    stream.snapshot(&mut result, &mut attrs)?;
    for (v, attr) in result.iter().zip(attrs) {
        assert_eq!(v.position[2], 2.);
        assert_eq!(v.normal, [0., 0., 1.]);
        assert_eq!(attr.tangent, [1., 0., 0., -1.]);
    }
    // A shared mesh can simultaneously own an endpoint and an occluder.
    let mut shared = layers(&ctx, &rest, &tex, &[0.5])?;
    shared.set(1, layer(&chain, &tex, -2.))?;
    shared.set(2, layer(&chain, &tex, 3.))?;
    let mut sampler = GpuVisibility::new(&d, [13, 9])?;
    sampler
        .run(shared.queries(&mut cache, flag)?, PrimaryCamera::default())?
        .wait()?;
    for changed in [false, true, false] {
        if changed {
            driver
                .evaluate(
                    &Pose {
                        joints: vec![Mat4::IDENTITY],
                        inverse_mesh: Mat4::IDENTITY,
                        inverse_bind: vec![Mat4::IDENTITY],
                        weights: vec![0.25],
                    },
                    &stream,
                )?
                .wait()?;
        }
        let snapshot = cache.gpu_poses()?;
        assert_eq!(snapshot.stats().upload_bytes, 4);
        sampler.run(snapshot, PrimaryCamera::default())?.wait()?;
    }
    if d.supports_partitioned_queries() {
        let dense = layers(&ctx, &chain, &tex, &[1., 2., 4.])?;
        let mut part = QueryCache::new(&d);
        part.policy.tlas.mode = TlasMode::Partitioned;
        part.policy.min_capacity = 9;
        q.run(dense.queries(&mut part, flag)?, &rays, 255)?.wait()?;
        for (index, w) in [0.5, 0.5, 0.75].into_iter().enumerate() {
            driver
                .evaluate(
                    &Pose {
                        joints: vec![Mat4::IDENTITY],
                        inverse_mesh: Mat4::IDENTITY,
                        inverse_bind: vec![Mat4::IDENTITY],
                        weights: vec![w],
                    },
                    &stream,
                )?
                .wait()?;
            let snapshot = part.gpu_poses()?;
            assert_eq!(
                snapshot.stats().instance_writes,
                if index == 1 { 0 } else { 3 }
            );
            q.run(snapshot, &rays, 255)?.wait()?;
            assert_eq!(d.read_f32(q.texture())?[0][2], 1. + w);
            if index == 0 {
                continue;
            }
            q.run(part.gpu_poses()?, &rays, 255)?.wait()?;
            assert_eq!(d.read_f32(q.texture())?[0][2], 1. + w);
        }
    }
    Ok(())
}

#[test]
fn extreme_affine_normal_is_unit_length() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let mut src = Scene3D::new(&ctx);
    let mut item = layer(&chain, &tex, 0.5);
    item.model *= Mat4::from_scale(Vec3::new(1e10, 1e10, 1.));
    src.set(0, item)?;
    let mut cache = QueryCache::new(&d);
    let mut q = GpuQueries::new(&d, [1, 1])?;
    let rays = d.upload([1, 2], &[[1., 0., 0., 0.], [0., 0., 1., 1.]])?;
    q.run(src.queries(&mut cache, flag)?, &rays, 1)?.wait()?;
    let out = d.read_f32(q.texture())?;
    assert_eq!(out[0][3], 1.);
    assert!((out[1][2] + 1.).abs() < 1e-5, "{out:?}");
    Ok(())
}
