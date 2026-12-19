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
fn material_only_edits_keep_history_and_policy_changes_invalidate_it() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let mut scene = layers(&ctx, &chain, &tex, &[0.5, -2.])?;
    let mut cache = QueryCache::new(&d);
    let mut sampler = GpuSceneSampler::new(&d, [8, 8], Settings::new(Strategy::Direct), 1)?;
    let calls = std::cell::Cell::new(0usize);
    let policy = |id| {
        calls.set(calls.get() + 1);
        flag(id)
    };
    sampler
        .run(scene.queries(&mut cache, policy)?, frame(0))?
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
        .run(scene.queries(&mut cache, policy)?, frame(1))?
        .wait()?;
    let image = sampler.texture().expect("completed sample");
    assert_eq!(image.size(), (8, 3 * 8));
    let packed = d.read_f32(image)?;
    let estimates = sampler.read()?;
    assert!(estimates.iter().any(|v| v.age > 0));
    assert!(estimates.iter().any(|v| v.key.is_some_and(|id| id > 65535)));
    for (i, sample) in estimates.iter().enumerate() {
        let [hit, signature, obj, prim] = packed[128 + i];
        assert_eq!(hit, 1.);
        assert_eq!(obj, 1.);
        assert!(prim == 0. || prim == 1.);
        assert_eq!(sample.key.unwrap() >> 16, signature as u32 >> 1);
        assert_eq!(&packed[64 + i][..3], &sample.rgb);
    }
    let view = scene.queries(&mut cache, |id| QueryFlags {
        mask: 2,
        ..policy(id)
    })?;
    sampler.run(view, frame(2))?.wait()?;
    assert!(sampler.read()?.iter().all(|v| v.age == 0));
    let view = scene.queries(&mut cache, |_| QueryFlags {
        mask: 2,
        endpoints: false,
    })?;
    assert!(sampler.run(view, frame(3)).is_err());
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

#[cfg(feature = "vulkan")]
#[test]
fn vulkan_pose_writes_blas_rows_only_for_changed_meshes() -> Result<()> {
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
        for (z, offset, writes) in [(1., 0., 1), (2., 0., 0), (2., 1., 1)] {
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
        &[Attributes::default(); 4],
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
            // rebuild at i == 3. Only the shader row needs a fresh stamp.
            assert_eq!(view.stats().instance_writes, 0);
            assert_eq!(view.stats().upload_bytes, 80);
        }
        let _submit = q.run(view, &rays, 255)?;
        assert_eq!(d.read_f32(q.texture())?[0], [1., 1., 1. + 2. * k, 1.]);
    }
    // A shared mesh can simultaneously own an endpoint and an occluder.
    // Invalidate just the edge whose pose version changed. The next
    // pose-only snapshot with unchanged inputs must accept history again.
    let mut shared = layers(&ctx, &rest, &tex, &[0.5])?;
    shared.set(1, layer(&chain, &tex, -2.))?;
    shared.set(2, layer(&chain, &tex, 3.))?;
    let mut sampler = GpuSceneSampler::new(&d, [13, 9], Settings::new(Strategy::Direct), 1)?;
    sampler
        .run(shared.queries(&mut cache, flag)?, frame(0))?
        .wait()?;
    for (i, changed) in [(1, false), (2, true), (3, false)] {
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
        sampler.run(snapshot, frame(i))?.wait()?;
        assert_eq!(sampler.read()?.iter().any(|s| s.age > 0), !changed);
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
fn resident_history_checks_endpoint_changes_on_gpu() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let scene = layers(&ctx, &chain, &tex, &[0.5, -2., 3.])?;
    let mut cache = QueryCache::new(&d);
    let mut sampler = GpuSceneSampler::new(&d, [13, 9], Settings::new(Strategy::Direct), 1)?;
    sampler.prewarm_transforms(TransformStream::LocalDirty);
    sampler
        .run(scene.queries(&mut cache, flag)?, frame(0))?
        .wait()?;
    assert!(sampler.read()?.iter().all(|s| s.age == 0));
    for (i, (end, prop, keep)) in [
        (-2., 3., true),
        (-2., 4., true),
        (-3., 4., false),
        (-3., 4., true),
    ]
    .into_iter()
    .enumerate()
    {
        let rows = d.upload(
            [3, 3],
            &[
                [1., 0., 0., 0.],
                [1., 0., 0., 0.],
                [1., 0., 0., 0.],
                [0., 1., 0., 0.],
                [0., 1., 0., 0.],
                [0., 1., 0., 0.],
                [0., 0., 1., 0.5],
                [0., 0., 1., end],
                [0., 0., 1., prop],
            ],
        )?;
        sampler
            .run(cache.gpu_transforms(&rows)?, frame(1 + i as u32))?
            .wait()?;
        let out = sampler.read()?;
        assert!(out.iter().all(|v| (v.rgb[0] - 1.).abs() < 1e-5));
        assert_eq!(out.iter().any(|v| v.age > 0), keep, "step {i}");
    }
    Ok(())
}

#[test]
fn adaptive_cost_uses_device_timestamps_and_resets_on_camera_cuts() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    if !ctx.capabilities().gpu_timestamps {
        return Ok(());
    }
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let scene = layers(&ctx, &chain, &tex, &[0.5, -2.])?;
    let mut cache = QueryCache::new(&d);
    let view = scene.queries(&mut cache, flag)?;
    let mut sampler = GpuSceneSampler::new(&d, [32, 17], Settings::new(Strategy::Direct), 1)?;
    for invalid in [(0, 1.), (1, 0.), (1, f32::NAN)] {
        assert!(sampler.adaptive_budget(Some(invalid)).is_err());
    }
    for target in [1e-6, 10000.] {
        sampler.adaptive_budget(Some((1, target)))?;
        assert!(sampler.allocation().is_none());
        for i in 0..11 {
            sampler.adaptive_budget(Some((1, target)))?;
            if i != 0 {
                assert!(sampler.allocation().is_some());
            }
            sampler
                .run(
                    view,
                    CameraFrame {
                        generation: u32::from(i == 10),
                        ..frame(i)
                    },
                )?
                .wait()?;
            let counts = d.read_f32(sampler.allocation().unwrap())?;
            assert!(
                counts
                    .iter()
                    .all(|s| (1.0..=4.0).contains(&s[0]) && s.iter().all(|v| v.is_finite()))
            );
            if i == 0 || i == 10 {
                assert!(counts.iter().all(|s| s[0] == 4. && s[2] < 0.));
            }
            if i == 1 && target < 1. {
                assert!(counts.iter().all(|s| s[3] == 0.8125));
            }
            if i == 9 {
                let expected = if target < 1. { 0. } else { 1. };
                assert!(counts.iter().all(|s| s[3] == expected), "{:?}", counts[0]);
            }
        }
    }
    sampler.adaptive_budget(None)?;
    assert!(sampler.allocation().is_none());
    Ok(())
}

#[test]
fn folded_shared_edge_is_a_blocker_in_both_directions() -> Result<()> {
    use tileink::scene3d::sampling::restir::{GpuSparse, Inputs};
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    for half_edge in [1., 131_072.] {
        // A small barycentric weight on the tall vertex is still 10 cm above
        // the shared edge. A true intersection must survive self-hit rejection.
        let verts = [
            [0., -half_edge, 0.],
            [0., half_edge, 0.],
            [1., 0., 0.],
            [0., 0., 1e6],
        ]
        .map(|position| Vertex {
            position,
            ..vertices()[0]
        });
        let mesh = Mesh::new(&ctx, &verts, &[0, 1, 2, 0, 1, 3])?;
        let chain = LodChain::new(&mesh);
        let tex = ctx.create_texture(1, 1)?;
        let src = layers(&ctx, &chain, &tex, &[0.])?;
        let mut cache = QueryCache::new(&d);
        let scene = src.queries(&mut cache, |_| flag(1))?;
        let callbacks = "
TiCandidate ti_propose(TiConfig c,TI_IMAGE image,uint2 p,float4 entry,uint draw){
    return ti_discrete(entry);
}
TiReplay ti_trace(TiConfig c,TI_IMAGE image,uint2 p,uint key,uint depth,float3 u,float4 prior){
    return (TiReplay)0;
}
TiPath ti_evaluate(TiConfig c,TI_IMAGE image,uint2 p,uint key,uint prefix,float4 state){
    float3 a=float3(0.1,0,0), b=float3(-0.1,0,0.2);
    uint2 face=uint2(0,0), none=uint2(~0u,~0u);
    float x=ti_transmittance(a,b-a,0,1,face,none,255);
    float y=ti_transmittance(b,a-b,0,1,none,face,255);
    TiPath v=ti_path(float3(x,y,1),1.0f,1u,true,1u);
    return ti_edge(v,c,0u,float4(1,1,1,1),float4(1,1,0.6f,0.6f),false,1.0f);
}";
        let mut gpu = GpuSparse::new_scene(&d, [1, 1], Settings::new(Strategy::Direct), callbacks)?;
        let receivers = d.upload(
            [1, 4],
            &[[0., 0., 1., 1.], [1., 1., 0., 0.], [0.; 4], [1.; 4]],
        )?;
        gpu.run_scene(Inputs {
            number: 0,
            generation: 0,
            receivers: &receivers,
            proposals: scene,
            draws: 1,
            candidates: 1,
            allocation: None,
        })?
        .wait()?;
        let value = gpu.read()?[0].rgb;
        assert_eq!(value, [0., 0., 1.], "half edge {half_edge}");
    }
    Ok(())
}

#[test]
fn triangle_callback_exposes_three_translated_positions() -> Result<()> {
    use tileink::scene3d::sampling::restir::{GpuSparse, Inputs};
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let src = layers(&ctx, &chain, &tex, &[2.])?;
    let mut cache = QueryCache::new(&d);
    let scene = src.queries(&mut cache, |_| flag(1))?;
    // All three vertices lie at Z=2. Translation-free edges would produce (2,0,0).
    let callbacks = "
TiCandidate ti_propose(TiConfig c,TI_IMAGE image,uint2 p,float4 entry,uint draw){
    return ti_discrete(entry);
}
TiReplay ti_trace(TiConfig c,TI_IMAGE image,uint2 p,uint key,uint depth,float3 u,float4 prior){
    return (TiReplay)0;
}
TiPath ti_evaluate(TiConfig c,TI_IMAGE image,uint2 p,uint key,uint prefix,float4 state){
    float3 a,b,d;
    ti_triangle(0,0,a,b,d);
    TiPath v=ti_path(float3(a.z,b.z,d.z),1.0f,1u,true,1u);
    return ti_edge(v,c,0u,float4(1,1,1,1),float4(1,1,0.6f,0.6f),false,1.0f);
}";
    let mut gpu = GpuSparse::new_scene(&d, [1, 1], Settings::new(Strategy::Direct), callbacks)?;
    let receivers = d.upload(
        [1, 4],
        &[[0., 0., 1., 1.], [1., 1., 0., 0.], [0.; 4], [1.; 4]],
    )?;
    gpu.run_scene(Inputs {
        number: 0,
        generation: 0,
        receivers: &receivers,
        proposals: scene,
        draws: 1,
        candidates: 1,
        allocation: None,
    })?
    .wait()?;
    let value = gpu.read()?[0].rgb;
    assert!(value.iter().all(|v| (*v - 2.).abs() < 1e-5), "{value:?}");
    Ok(())
}

#[test]
fn pixel_feedback_shares_the_candidate_dispatch() -> Result<()> {
    let Some((mut ctx, _)) = device()? else {
        return Ok(());
    };
    if !ctx.capabilities().gpu_timestamps {
        return Ok(());
    }
    ctx.set_pass_profiling(true)?;
    let d = SamplingDevice::new(&ctx);
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let source = layers(&ctx, &chain, &tex, &[0.5, -2.])?;
    let mut cache = QueryCache::new(&d);
    let scene = source.queries(&mut cache, flag)?;
    let mut sampler = GpuSceneSampler::new(&d, [13, 9], Settings::new(Strategy::Direct), 1)?;
    let mut reference = None;
    for enabled in [false, true, false] {
        sampler.adaptive_budget(enabled.then_some((1, 1e-6)))?;
        let result = sampler
            .run(scene, frame(0))?
            .wait_with_gpu_profile()?
            .unwrap();
        let passes = result
            .passes
            .iter()
            .filter(|p| p.grid == Some([2, 2, 1]))
            .count();
        assert_eq!(*reference.get_or_insert(passes), passes);
        if enabled {
            let first = d.read_f32(sampler.allocation().unwrap())?;
            assert!(first.iter().all(|v| *v == [4., 0., -1., 1.]));
            sampler.run(scene, frame(1))?.wait()?;
            let next = d.read_f32(sampler.allocation().unwrap())?;
            assert!(next.iter().all(|v| v[2] >= 0. && v[3] < 1.));
        } else {
            assert!(sampler.allocation().is_none());
        }
    }
    // A generation-only sampler has a single reservoir. Its prior
    // observation must be consumed before any generation lane writes it.
    let mut settings = Settings::new(Strategy::Direct);
    settings.history_limit = 0;
    settings.spatial_passes = 0;
    let mut single = GpuSceneSampler::new(&d, [13, 9], settings, 1)?;
    single.adaptive_budget(Some((1, 1e-6)))?;
    for i in 0..3 {
        single.run(scene, frame(i))?.wait()?;
    }
    assert!(
        d.read_f32(single.allocation().unwrap())?
            .iter()
            .all(|v| v[2] >= 0. && v[3] < 1.)
    );
    Ok(())
}

#[test]
fn endpoint_edit_invalidates_budget_only_on_transition() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    if !ctx.capabilities().gpu_timestamps {
        return Ok(());
    }
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let src = layers(&ctx, &chain, &tex, &[0.5, -2.])?;
    let mut cache = QueryCache::new(&d);
    let mut sampler = GpuSceneSampler::new(&d, [13, 9], Settings::new(Strategy::Direct), 1)?;
    sampler.adaptive_budget(Some((1, 1e-6)))?;
    sampler
        .run(src.queries(&mut cache, flag)?, frame(0))?
        .wait()?;
    let rows = d.upload(
        [2, 3],
        &[
            [1., 0., 0., 0.],
            [1., 0., 0., 0.],
            [0., 1., 0., 0.],
            [0., 1., 0., 0.],
            [0., 0., 1., 0.5],
            [0., 0., 1., -3.],
        ],
    )?;
    let view = cache.gpu_transforms(&rows)?;
    for i in 1..=3 {
        sampler.run(view, frame(i))?.wait()?;
        let a = d.read_f32(sampler.allocation().unwrap())?;
        assert!(
            a.iter().all(|s| (s[2] < 0.) == (i == 1)),
            "frame {i}: {:?}",
            a[0]
        );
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

#[test]
fn moving_unoccluded_receivers_preserve_constant_visibility() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let src = layers(&ctx, &chain, &tex, &[0.5, -2.])?;
    let mut cache = QueryCache::new(&d);
    let view = src.queries(&mut cache, flag)?;
    let mut sampler = GpuSceneSampler::new(&d, [960, 540], Settings::new(Strategy::Direct), 1)?;
    for number in 0..=1008 {
        sampler
            .run(
                view,
                CameraFrame {
                    view_projection: Mat4::from_translation(Vec3::X * (number as f32 / 960.)),
                    number,
                    draws: 8,
                    candidates: 1,
                    generation: 0,
                    allocation: None,
                },
            )?
            .wait()?;
        if number != 216 && number != 1008 && number % 48 != 0 {
            continue;
        }
        let values = sampler.read()?;
        let bad = values
            .iter()
            .enumerate()
            .filter(|(_, v)| (v.rgb[0] - 1.).abs() > 1e-5)
            .collect::<Vec<_>>();
        assert!(
            bad.is_empty(),
            "frame {number}: {} outliers, first {:?}",
            bad.len(),
            bad.first().map(|(i, v)| (i, v.rgb, v.age))
        );
    }
    Ok(())
}

#[test]
fn quad_feedback_rounds_up_and_preserves_subpixel_draws() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    if !ctx.capabilities().gpu_timestamps {
        return Ok(());
    }
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let src = layers(&ctx, &chain, &tex, &[0.5, -2.])?;
    let mut cache = QueryCache::new(&d);
    let view = src.queries(&mut cache, flag)?;
    let mut sampler = GpuSceneSampler::new(&d, [13, 9], Settings::new(Strategy::Direct), 1)?;
    sampler.adaptive_budget_at(Some((1, 1e-6)), FeedbackRate::Quad)?;
    for i in 0..12 {
        sampler
            .run(
                view,
                CameraFrame {
                    generation: u32::from(i >= 10),
                    draws: 2,
                    ..frame(i)
                },
            )?
            .wait()?;
        let tex = sampler.allocation().unwrap();
        assert_eq!(tex.size(), (7, 5));
        let values = d.read_f32(tex)?;
        assert!(values.iter().all(|v| v[0] == 1. || v[0] == 2.));
        if i == 0 || i == 10 {
            assert!(values.iter().all(|v| v[0] == 2. && v[2] < 0.));
        }
        assert!(sampler.read()?.iter().all(|s| (s.rgb[0] - 1.).abs() < 1e-5));
    }
    sampler.adaptive_budget(Some((1, 1.)))?;
    assert!(sampler.allocation().is_none());
    Ok(())
}

#[test]
fn quad_feedback_does_not_mistake_spatial_contrast_for_flicker() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    if !ctx.capabilities().gpu_timestamps {
        return Ok(());
    }
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let mut scene = Scene3D::new(&ctx);
    scene.set(0, layer(&chain, &tex, 0.5))?;
    let mut endpoint = layer(&chain, &tex, -2.);
    endpoint.model *= Mat4::from_scale(Vec3::splat(0.01));
    scene.set(1, endpoint)?;
    let mut blocker = layer(&chain, &tex, -0.1);
    blocker.model.w_axis.x = 4.;
    scene.set(2, blocker)?;
    let mut cache = QueryCache::new(&d);
    let view = scene.queries(&mut cache, flag)?;
    let mut sampler = GpuSceneSampler::new(&d, [2, 2], Settings::new(Strategy::Direct), 1)?;
    sampler.adaptive_budget_at(Some((1, 1.)), FeedbackRate::Quad)?;
    for number in 0..16 {
        sampler.run(view, frame(number))?.wait()?;
    }
    let hits = sampler.read()?;
    for (i, h) in hits.iter().enumerate() {
        assert!(
            (h.rgb[0] - if i % 2 == 0 { 1. } else { 0. }).abs() < 1e-5,
            "{i} {:?}",
            h.rgb
        );
    }
    let feedback = d.read_f32(sampler.allocation().unwrap())?[0];
    assert!(
        (feedback[1] - 0.5).abs() < 1e-5 && (0.0..1e-5).contains(&feedback[2]),
        "{feedback:?}"
    );
    Ok(())
}

#[test]
fn fresh_geometry_restores_rgb_on_rejection_and_cut() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let scene = layers(&ctx, &chain, &tex, &[0.5, -2.])?;
    let mut cache = QueryCache::new(&d);
    let view = scene.queries(&mut cache, flag)?;
    let mut settings = Settings::new(Strategy::Direct);
    settings.spatial_passes = 0;
    let mut sampler = GpuSceneSampler::new(&d, [13, 9], settings, 1)?;
    for i in 0..4 {
        let mut camera = frame(i);
        camera.generation = u32::from(i >= 3);
        if i == 1 {
            camera.view_projection = Mat4::from_translation(Vec3::X * 8.);
        }
        sampler.run(view, camera)?.wait()?;
        let expected = if i == 1 { 0. } else { 1. };
        let records = sampler.read()?;
        assert!(
            records
                .iter()
                .all(|s| s.rgb.iter().all(|x| (x - expected).abs() < 1e-5))
        );
    }
    Ok(())
}
