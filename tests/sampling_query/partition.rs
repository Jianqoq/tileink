use super::*;
#[test]
fn partitioned_and_standard_hits_match_after_edits_and_mode_changes() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let mut scene = Scene3D::new(&ctx);
    let at = |x: f32, z: f32| SceneInstance {
        model: Mat4::from_translation(Vec3::new(x, 0., z)),
        ..layer(&chain, &tex, z)
    };
    for id in 0..257 {
        scene.set(id, at((id % 17) as f32 * 10., (id / 17) as f32 + 1.))?;
    }
    let mut normal = QueryCache::new(&d);
    normal.policy.tlas.mode = TlasMode::Standard;
    let mut split = QueryCache::new(&d);
    split.policy.tlas.mode = TlasMode::Partitioned;
    split.policy.tlas.group_size = 32;
    let available = d.supports_partitioned_queries();
    eprintln!("Native PTLAS available={available}");
    if !available {
        assert!(scene.tracked_queries(&mut split).is_err());
        assert!(std::env::var_os("TILEINK_REQUIRE_PTLAS").is_none());
        split.policy.tlas.mode = TlasMode::Standard;
        assert_eq!(
            scene.tracked_queries(&mut split)?.tlas_mode(),
            TlasMode::Standard
        );
        return Ok(());
    }
    let mut q = GpuQueries::new(&d, [17, 1])?;
    let mut inputs = (0..17)
        .map(|i| [10. * i as f32, 0., 0., 0.])
        .collect::<Vec<_>>();
    inputs.extend([[0., 0., 1., 100.]; 17]);
    let rays = d.upload([17, 2], &inputs)?;
    for i in 0..9 {
        match i {
            1 => {
                scene.set(1, at(90., 0.5))?;
            }
            2 => {
                scene.remove(4);
            }
            3 => {
                scene.set(555, at(40., 0.25))?;
            }
            4 | 8 => split.policy.tlas.mode = TlasMode::Standard,
            5 => split.policy.tlas.mode = TlasMode::Partitioned,
            6 => {
                split.policy.max_refits = 0;
                scene.set(2, at(10., 0.25))?;
            }
            7 => split.policy.min_capacity = 600,
            _ => {}
        }
        let a = scene.tracked_queries(&mut normal)?;
        q.run(a, &rays, 255)?.wait()?;
        let reference = d.read_f32(q.texture())?;
        let b = scene.tracked_queries(&mut split)?;
        assert_eq!(
            b.tlas_mode(),
            if i == 4 || i == 8 {
                TlasMode::Standard
            } else {
                TlasMode::Partitioned
            }
        );
        if i == 1 {
            assert_eq!(b.stats().instance_writes, 1);
            assert_eq!(b.stats().partitions_touched_upper_bound, 1);
        }
        q.run(b, &rays, 255)?.wait()?;
        let result = d.read_f32(q.texture())?;
        for (h, r) in result[..17].iter().zip(&reference[..17]) {
            assert_eq!(
                b.instance_id(h[0] as u32),
                a.instance_id(r[0] as u32),
                "step {i}"
            );
            assert_eq!(&h[2..], &r[2..], "step {i}");
        }
    }
    Ok(())
}

#[test]
fn partition_batch_compacts_holes_without_revisiting_unchanged_instances() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let mut scene = Scene3D::new(&ctx);
    for id in 1..=100 {
        scene.set(id, layer(&chain, &tex, 8.))?;
    }
    let mut q = GpuQueries::new(&d, [1, 1])?;
    let rays = d.upload([1, 2], &[[1., 0., 0., 0.], [0., 0., 1., 10.]])?;
    let mut cache = QueryCache::new(&d);
    if d.supports_partitioned_queries() {
        cache.policy.tlas.mode = TlasMode::Partitioned;
    }
    cache.policy.tlas.group_size = 8;
    cache.policy.min_capacity = 125;
    q.run(scene.tracked_queries(&mut cache)?, &rays, 255)?
        .wait()?;
    for id in [1, 20, 40, 99] {
        scene.remove(id);
    }
    scene.set(100, layer(&chain, &tex, 2.))?;
    scene.set(200, layer(&chain, &tex, 3.))?;
    let v = scene.tracked_queries(&mut cache)?;
    assert_eq!(v.stats().checked_instances, 6);
    assert_eq!(v.stats().instance_writes, 6);
    q.run(v, &rays, 255)?.wait()?;
    assert_eq!(
        v.instance_id(d.read_f32(q.texture())?[0][0] as u32),
        Some(100)
    );
    for id in [100, 200] {
        scene.remove(id);
    }
    for id in [0, 101] {
        scene.set(id, layer(&chain, &tex, 4.))?;
    }
    let v = scene.tracked_queries(&mut cache)?;
    assert_eq!(v.stats().checked_instances, 4);
    q.run(v, &rays, 255)?.wait()?;
    assert_eq!(d.read_f32(q.texture())?[0][2], 4.);
    for id in 201..=208 {
        scene.set(id, layer(&chain, &tex, 1.))?;
    }
    let v = scene.tracked_queries(&mut cache)?;
    assert_eq!(v.stats().instance_writes, 8);
    assert_eq!(v.stats().checked_instances, 8);
    q.run(v, &rays, 255)?.wait()?;
    assert_eq!(d.read_f32(q.texture())?[0][2], 1.);
    assert_eq!(
        scene.tracked_queries(&mut cache)?.stats().checked_instances,
        0
    );
    Ok(())
}

#[test]
fn compacted_stream_keeps_unchanged_partitions_and_handles_empty_frames() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    if !d.supports_partitioned_queries() {
        return Ok(());
    }
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let mut scene = Scene3D::new(&ctx);
    let mut cache = QueryCache::new(&d);
    cache.policy.tlas.mode = TlasMode::Partitioned;
    cache.policy.tlas.group_size = 8;
    cache.policy.min_capacity = 128;
    let mut q = GpuQueries::new(&d, [99, 1])?;
    let mut origins = Vec::new();
    let mut rows = vec![[0.; 4]; 3 * 99];
    for i in 0..99 {
        let x = i as f32 * 10.;
        let mut a = layer(&chain, &tex, 0.5);
        a.model.w_axis.x = x;
        scene.set(i as u64, a)?;
        origins.push([x, 0., 0., 0.]);
        for j in 0..3 {
            rows[99 * j + i] = a.model.row(j).to_array();
        }
    }
    origins.resize(198, [0., 0., 1., 1.]);
    let rays = d.upload([99, 2], &origins)?;
    q.run(scene.tracked_queries(&mut cache)?, &rays, 255)?
        .wait()?;
    for index in [1, 98, 98, 7, 7, 51, 0] {
        rows[198 + index][3] = 0.25;
        let data = d.upload([99, 3], &rows)?;
        q.run(cache.gpu_transforms(&data)?, &rays, 255)?.wait()?;
        for (i, p) in d.read_f32(q.texture())?[..99].iter().enumerate() {
            assert_eq!(p[2], rows[198 + i][3], "changed {index} checking {i}");
        }
    }
    Ok(())
}

#[test]
fn gpu_policy_switch_uses_live_transforms() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    if !d.supports_partitioned_queries() {
        return Ok(());
    }
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let scene = layers(&ctx, &chain, &tex, &[0.75])?;
    let mut cache = QueryCache::new(&d);
    cache.policy.tlas.mode = TlasMode::Standard;
    let mut pass = GpuVisibility::new(&d, [1, 1])?;
    pass.run(scene.tracked_queries(&mut cache)?, PrimaryCamera::default())?
        .wait()?;
    for (mode, size) in [
        (TlasMode::Standard, 256),
        (TlasMode::Partitioned, 256),
        (TlasMode::Partitioned, 32),
        (TlasMode::Standard, 32),
    ] {
        cache.policy.tlas.mode = mode;
        cache.policy.tlas.group_size = size;
        let rows = d.upload(
            [1, 3],
            &[[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.25]],
        )?;
        let view = cache.gpu_transforms(&rows)?;
        assert_eq!(view.tlas_mode(), mode);
        if mode == TlasMode::Partitioned {
            assert_eq!(
                view.partition_count(),
                (view.capacity() as u32).div_ceil(size)
            );
            assert_eq!(view.stats().update, Update::Rebuild);
        }
        pass.run(view, PrimaryCamera::default())?.wait()?;
        assert_eq!(d.read_f32(pass.hits())?[0][3], 0.25);
    }
    Ok(())
}

#[test]
fn fixed_layout_survives_alternating_dense_and_static_updates() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let scene = layers(&ctx, &chain, &tex, &[0.75])?;
    for mode in [TlasMode::Standard, TlasMode::Partitioned] {
        if mode == TlasMode::Partitioned && !d.supports_partitioned_queries() {
            continue;
        }
        let mut cache = QueryCache::new(&d);
        cache.policy.tlas.mode = mode;
        // Exercise spare records without triggering an age rebuild.
        cache.policy.min_capacity = 16_384;
        let mut pass = GpuVisibility::new(&d, [1, 1])?;
        pass.run(scene.tracked_queries(&mut cache)?, PrimaryCamera::default())?
            .wait()?;
        let mut allocation = None;
        for i in 0..32 {
            let phase = i % 16;
            let z = if phase < 5 {
                0.25 + phase as f32 / 16.
            } else {
                0.5
            };
            let rows = d.upload(
                [1, 3],
                &[[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., z]],
            )?;
            let view = cache.gpu_transforms(&rows)?;
            assert_eq!(view.tlas_mode(), mode);
            pass.run(view, PrimaryCamera::default())?.wait()?;
            let bytes = view.acceleration_bytes().total();
            assert_eq!(*allocation.get_or_insert(bytes), bytes);
            assert_eq!(
                view.stats().partitions_touched_upper_bound,
                view.partition_count() as usize
            );
            assert_eq!(view.stats().update, Update::Refit);
            assert!(view.stats().top_reused);
            assert_eq!(d.read_f32(pass.hits())?[0][3], z);
        }
    }
    Ok(())
}

#[test]
fn live_slots_survive_layout_changes_spares_and_invalid_rows() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let scene = layers(&ctx, &chain, &tex, &[0.75, 0.9])?;
    let mut cache = QueryCache::new(&d);
    cache.policy.min_capacity = 129;
    cache.policy.tlas.mode = TlasMode::Standard;
    let mut pass = GpuVisibility::new(&d, [3, 3])?;
    pass.run(scene.tracked_queries(&mut cache)?, PrimaryCamera::default())?
        .wait()?;
    for (mode, z, winner, expected) in [
        (TlasMode::Standard, 0.2, 1., 0.2),
        (TlasMode::Partitioned, 0.2, 1., 0.2),
        (TlasMode::Partitioned, 0.8, 0., 0.75),
        (TlasMode::Standard, f32::NAN, 0., 0.75),
        (TlasMode::Standard, 0.1, 1., 0.1),
        (TlasMode::Standard, 0.1, 1., 0.1),
        (TlasMode::Standard, -1., 1., 0.1),
    ] {
        if mode == TlasMode::Partitioned && !d.supports_partitioned_queries() {
            continue;
        }
        // A finite affine with an overflowing inverse must not replace the last good pose.
        let x = if z < 0. {
            [1e-20, 0., 0., 1e20]
        } else {
            [1., 0., 0., 0.]
        };
        let valid = if !d.supports_partitioned_queries() && z.is_nan() {
            0.8
        } else {
            z
        };
        let rows = d.upload(
            [2, 3],
            &[
                [1., 0., 0., 0.],
                x,
                [0., 1., 0., 0.],
                [0., 1., 0., 0.],
                [0., 0., 1., 0.75],
                [0., 0., 1., valid],
            ],
        )?;
        cache.policy.tlas.mode = mode;
        let v = cache.gpu_transforms(&rows)?;
        pass.run(v, PrimaryCamera::default())?.wait()?;
        let hit = d.read_f32(pass.hits())?;
        for i in 0..9 {
            assert_eq!(hit[9 + i][0], winner);
            assert!((hit[i][3] - expected).abs() < 1e-6);
        }
    }
    Ok(())
}

#[test]
fn dirty_slot_stream_deduplicates_and_skips_padding() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let scene = layers(&ctx, &chain, &tex, &[0.75, 0.9])?;
    let list = d.upload(
        [3, 2],
        &[[-1.; 4], [1.; 4], [9.; 4], [f32::NAN; 4], [0.5; 4], [1.; 4]],
    )?;
    let pad = d.upload([1, 1], &[[-1.; 4]])?;
    for mode in [TlasMode::Standard, TlasMode::Partitioned] {
        if mode == TlasMode::Partitioned && !d.supports_partitioned_queries() {
            continue;
        }
        let mut cache = QueryCache::new(&d);
        cache.policy.tlas.mode = mode;
        let mut pass = GpuVisibility::new(&d, [1, 1])?;
        pass.run(scene.tracked_queries(&mut cache)?, PrimaryCamera::default())?
            .wait()?;
        for (z, slots) in [(0.2, &list), (0.2, &pad), (0.3, &list)] {
            let rows = d.upload(
                [2, 3],
                &[
                    [1., 0., 0., 0.],
                    [1., 0., 0., 0.],
                    [0., 1., 0., 0.],
                    [0., 1., 0., 0.],
                    [0., 0., 1., 0.75],
                    [0., 0., 1., z],
                ],
            )?;
            let view = cache.gpu_dirty_transforms(&rows, slots)?;
            pass.run(view, PrimaryCamera::default())?.wait()?;
            assert!((d.read_f32(pass.hits())?[0][3] - z).abs() < 1e-6);
            assert_eq!(view.tlas_mode(), mode);
        }
    }
    Ok(())
}

#[test]
fn sparse_motion_catches_up_stopped_instances_in_both_history_images() -> Result<()> {
    let Some((mut ctx, _)) = device()? else {
        return Ok(());
    };
    ctx.set_pass_profiling(true)?;
    let d = SamplingDevice::new(&ctx);
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    const COUNT: usize = 33;
    let mut depths = [0.8; COUNT];
    depths[32] = 0.25;
    let scene = layers(&ctx, &chain, &tex, &depths)?;
    // Slots 0 and 32 share a bit position in different words. Slot 31
    // exercises the high bit, and slot 32 appears twice.
    let dirty = d.upload([4, 1], &[[0.; 4], [31.; 4], [32.; 4], [32.; 4]])?;
    let pad = d.upload([1, 1], &[[-1.; 4]])?;
    for rotate in [false, true] {
        let mut cache = QueryCache::new(&d);
        let mut pass = GpuVisibility::new(&d, [32, 16])?;
        if rotate {
            pass.enable_secondary_motion();
        } else {
            pass.enable_motion();
        }
        pass.run(scene.tracked_queries(&mut cache)?, PrimaryCamera::default())?
            .wait()?;
        let mut previous = 0.;
        for (frame, (x, moved)) in [
            (0.125, true),
            (0.125, false),
            (0.125, false),
            (-0.125, true),
            (-0.125, false),
            (-0.125, false),
            (0.25, true), // dense producer, followed by two empty dirty lists
            (0.25, false),
            (0.25, false),
            (-0.25, true),
        ]
        .into_iter()
        .enumerate()
        {
            let mut rows = vec![[1., 0., 0., 0.]; COUNT];
            rows[32][3] = x;
            rows.extend([[0., 1., 0., 0.]; COUNT]);
            rows.extend(depths.map(|z| [0., 0., 1., z]));
            let rows = d.upload([COUNT as u32, 3], &rows)?;
            let view = if frame == 6 {
                cache.gpu_transforms(&rows)?
            } else {
                cache.gpu_dirty_transforms(&rows, if moved { &dirty } else { &pad })?
            };
            let profile = pass
                .run(view, PrimaryCamera::default())?
                .wait_with_gpu_profile()?
                .expect("profiled visibility");
            let v = d.read_f32(pass.hits())?[2 * 512 + 8 * 32 + 16];
            let expected = 16. * (previous - x);
            assert!(
                (v[0] - expected).abs() < 1e-4 && v[1].abs() < 1e-4,
                "rotate={rotate}, frame={frame}, motion={v:?}, expected={expected}"
            );
            if frame == 6 || (rotate && frame == 7) {
                // Reestablish a dense baseline in every rotating destination.
                assert!(
                    profile.passes.iter().any(|p| p.grid == Some([13, 1, 1])),
                    "missing dense capture at frame {frame}"
                );
            } else if frame >= 2 {
                // Sparse capture tests one mask bit per logical slot.
                assert!(
                    profile.passes.iter().any(|p| p.grid == Some([5, 1, 1])),
                    "missing sparse capture at frame {frame}"
                );
            }
            previous = x;
        }
    }
    Ok(())
}

#[test]
fn large_streamed_batch_stays_incremental() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let mut scene = Scene3D::new(&ctx);
    let mut cache = QueryCache::new(&d);
    const COUNT: usize = 40000;
    const DELTA: usize = 4097;
    cache.policy.min_capacity = COUNT;
    for id in 0..COUNT {
        scene.set(
            id as u64,
            layer(&chain, &tex, if id + 1 == COUNT { 0.25 } else { 0.5 }),
        )?;
    }
    let mut pass = GpuVisibility::new(&d, [1, 1])?;
    pass.run(scene.tracked_queries(&mut cache)?, PrimaryCamera::default())?
        .wait()?;
    for id in COUNT - DELTA..COUNT {
        assert!(scene.remove(id as u64));
    }
    let v = scene.tracked_queries(&mut cache)?;
    assert_eq!(v.stats().checked_instances, DELTA);
    assert_eq!(v.instance_id(COUNT as u32), None);
    pass.run(v, PrimaryCamera::default())?.wait()?;
    assert_eq!(d.read_f32(pass.hits())?[0][3], 0.5);
    Ok(())
}

#[test]
fn age_rebuild_keeps_stationary_slots_and_moving_neighbors() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let scene = layers(&ctx, &chain, &tex, &[0.5, 0.9])?;
    let mut cache = QueryCache::new(&d);
    if d.supports_partitioned_queries() {
        cache.policy.tlas.mode = TlasMode::Partitioned;
    }
    cache.policy.max_refits = 1;
    let mut pass = GpuVisibility::new(&d, [1, 1])?;
    pass.run(scene.tracked_queries(&mut cache)?, PrimaryCamera::default())?
        .wait()?;
    for (i, z) in [0.9, 0.9, 0.4, 0.8, 0.8, 0.3].into_iter().enumerate() {
        let rows = d.upload(
            [2, 3],
            &[
                [1., 0., 0., 0.],
                [1., 0., 0., 0.],
                [0., 1., 0., 0.],
                [0., 1., 0., 0.],
                [0., 0., 1., 0.5],
                [0., 0., 1., z],
            ],
        )?;
        let view = cache.gpu_transforms(&rows)?;
        pass.run(view, PrimaryCamera::default())?.wait()?;
        if i % 2 == 1 {
            assert_eq!(view.stats().update, Update::Rebuild);
        }
        assert_eq!(d.read_f32(pass.hits())?[0][3], z.min(0.5));
    }
    Ok(())
}

#[test]
fn split_world_stream_rebases_without_losing_local_depth() -> Result<()> {
    use glam::{DMat4, DVec3};
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let base = DVec3::new(1e9, -1e9, 1e9);
    let origin = SceneOrigin::near(base, 16.)?;
    assert!(SceneOrigin::near(base, 0.).is_err());
    assert!(SceneOrigin::world_rows(DMat4::ZERO).is_err());
    let model = DMat4::from_translation(base + DVec3::Z * 0.5);
    assert_eq!(origin.model(model)?.w_axis.z, 0.5);
    let next = SceneOrigin::near(base + DVec3::X * 16., 16.)?;
    let src = layers(&ctx, &chain, &tex, &[0.5])?;
    let pad = d.upload([1, 1], &[[-1.; 4]])?;
    for mode in [TlasMode::Standard, TlasMode::Partitioned] {
        if mode == TlasMode::Partitioned && !d.supports_partitioned_queries() {
            continue;
        }
        let mut cache = QueryCache::new(&d);
        cache.policy.tlas.mode = mode;
        let mut pass = GpuVisibility::new(&d, [1, 1])?;
        pass.run(src.tracked_queries(&mut cache)?, PrimaryCamera::default())?
            .wait()?;
        assert!(cache.gpu_world_transforms(&pad, origin, None).is_err());
        let far = SceneOrigin::near(DVec3::ZERO, 16.)?;
        for (i, cell) in [origin, origin, next, origin, far, origin]
            .into_iter()
            .enumerate()
        {
            let world = DMat4::from_translation(base + DVec3::Z * 0.501);
            let mut data = SceneOrigin::world_rows(world)?;
            if i >= 3 {
                data[0][0] = f32::NAN;
            }
            let rows = d.upload([1, 4], &data)?;
            let view = cache.gpu_world_transforms(&rows, cell, (i > 0).then_some(&pad))?;
            if cell == far {
                pass.run(view, PrimaryCamera::default())?.wait()?;
                continue;
            }
            let vp = cell.view_projection(DMat4::from_translation(-base))?;
            pass.run(
                view,
                PrimaryCamera {
                    view_projection: vp,
                    ..Default::default()
                },
            )?
            .wait()?;
            let out = d.read_f32(pass.hits())?;
            assert!((out[0][3] - 0.501).abs() < 1e-6, "{i}: {out:?}");
            assert_eq!(out[3][0], (base.x - cell.center().x) as f32);
        }
    }
    Ok(())
}

#[test]
fn invalid_initial_world_rows_preserve_the_authored_local_transform() -> Result<()> {
    use glam::DVec3;
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let depth = 0.500_976_56;
    let src = layers(&ctx, &chain, &tex, &[depth])?;
    let origin = SceneOrigin::near(DVec3::Z * (2f64.powi(40) + 65536.), 1.)?;
    let far = SceneOrigin::near(DVec3::ZERO, 1.)?;
    let bad = d.upload([1, 4], &[[0.; 4]; 4])?;
    for mode in [TlasMode::Standard, TlasMode::Partitioned] {
        if mode == TlasMode::Partitioned && !d.supports_partitioned_queries() {
            continue;
        }
        let mut cache = QueryCache::new(&d);
        cache.policy.tlas.mode = mode;
        let mut pass = GpuVisibility::new(&d, [1, 1])?;
        pass.run(src.tracked_queries(&mut cache)?, PrimaryCamera::default())?
            .wait()?;
        for cell in [origin, origin, far, origin] {
            let view = cache.gpu_world_transforms(&bad, cell, None)?;
            pass.run(view, PrimaryCamera::default())?.wait()?;
            if cell == origin {
                assert_eq!(d.read_f32(pass.hits())?[0][3], depth);
            }
        }
    }
    Ok(())
}

#[test]
fn untouched_world_slot_preserves_fraction_when_crossing_large_cell() -> Result<()> {
    use glam::DVec3;
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let src = layers(&ctx, &chain, &tex, &[16_777_216.])?;
    let initial = SceneOrigin::near(DVec3::ZERO, 0.5)?;
    let near = SceneOrigin::near(DVec3::Z * 16_777_215.5, 0.5)?;
    let bad = d.upload([1, 4], &[[0.; 4]; 4])?;
    for mode in [TlasMode::Standard, TlasMode::Partitioned] {
        if mode == TlasMode::Partitioned && !d.supports_partitioned_queries() {
            continue;
        }
        let mut cache = QueryCache::new(&d);
        cache.policy.tlas.mode = mode;
        let mut pass = GpuVisibility::new(&d, [1, 1])?;
        pass.run(src.tracked_queries(&mut cache)?, PrimaryCamera::default())?
            .wait()?;
        for cell in [initial, near, near, initial, near] {
            let view = cache.gpu_world_transforms(&bad, cell, None)?;
            pass.run(view, PrimaryCamera::default())?.wait()?;
            if cell == near {
                assert_eq!(d.read_f32(pass.hits())?[0][3], 0.5);
            }
        }
    }
    Ok(())
}
