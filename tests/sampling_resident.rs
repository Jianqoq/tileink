#[path = "support/graphics.rs"]
mod graphics;
use tileink::scene3d::sampling::{distribution::*, resident::*, *};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[test]
fn device_tables_conserve_mass_and_reject_empty_maps() -> Result<()> {
    let ctx = graphics::context()?;
    let d = SamplingDevice::new(&ctx);
    let weights = [1., 2., 0., 3., 4., 2.];
    let pixels = weights.map(|v| [v, 0., 0., 1.]);
    for kind in [Table::Cdf, Table::Alias, Table::Grid, Table::Slices(3)] {
        let size = if matches!(kind, Table::Grid | Table::Slices(_)) {
            [3, 2]
        } else {
            [6, 1]
        };
        let mut table = GpuDistribution::new(&d, size, kind)?;
        assert!(table.output().is_none());
        let image = d.upload(size, &pixels)?;
        table.update(&image)?.wait()?;
        let out = d.read_f32(table.output().unwrap())?;
        if kind == Table::Slices(3) {
            let reference = Slices::new([3, 2], &weights, 3)?;
            for (a, b) in out.iter().zip(reference.data()) {
                for k in 0..4 {
                    assert!((a[k] - b[k]).abs() < 0.0001, "{a:?} {b:?}");
                }
            }
        } else {
            let mut reconstructed = [0.; 6];
            for (i, p) in out.iter().enumerate() {
                assert!(
                    p[3] > 0. && (p[2] - weights[i] / 12.).abs() < 1e-5,
                    "{kind:?} {out:?}"
                );
                if kind == Table::Alias {
                    reconstructed[i] += p[0] / 6.;
                    reconstructed[p[1] as usize] += (1. - p[0]) / 6.;
                }
            }
            if kind == Table::Alias {
                assert!(
                    reconstructed
                        .iter()
                        .zip(weights)
                        .all(|(a, b)| (*a - b / 12.).abs() < 1e-6)
                );
            }
        }
        let mut tiles = GpuTiles::new(&d, 16, 64)?;
        tiles.generate(&table, 951, 9)?.wait()?;
        let proposals = d.read_f32(tiles.output().unwrap())?;
        let rng = Sampler::new(951, Sequences::uniform(Sequence::Pcg), 1)?.frame(9);
        let alias = AliasTable::new(&weights)?;
        let grid = Grid::new([3, 2], &weights)?;
        let cdf = Cdf::new(&weights)?;
        for (i, p) in proposals.iter().enumerate() {
            assert!(p[2] > 0. && p[3] > 0.);
            let uv = rng
                .sample_2d(
                    Address::new([(i / 64) as u32, (i % 64) as u32], Domain::LightChoice).at(0, 1),
                    0,
                )
                .unwrap();
            let key = match kind {
                Table::Alias => alias.sample(uv).unwrap().value,
                Table::Grid => {
                    let [x, y] = grid.sample(uv).unwrap().value;
                    x + 3 * y
                }
                Table::Cdf => cdf.sample(uv[0]).unwrap().value,
                Table::Slices(_) => {
                    assert!((0.0..1.).contains(&p[0]) && (0.0..1.).contains(&p[1]));
                    continue;
                }
            };
            assert_eq!(p[0] as usize, key);
            assert!((p[2] - weights[key] / 12.).abs() < 1e-5);
        }
        let empty = d.upload(size, &[[0.; 4]; 6])?;
        table.update(&empty)?.wait()?;
        assert!(
            d.read_f32(table.output().unwrap())?
                .iter()
                .all(|v| v[3] < 0.)
        );
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn feedback_uses_completed_time_without_host_target_readback() -> Result<()> {
    let ctx = graphics::context()?;
    let d = SamplingDevice::new(&ctx);
    let obs = d.upload([5, 4], &[[0., 1., 1., 0.]; 20])?;
    let mut budget = GpuBudget::new(&d, [5, 4])?;
    let mut timeline = GpuController::new(&d, 4.)?;
    let b = Adaptive {
        min: 1,
        target: 8,
        max: 16,
        ..Adaptive::default()
    };
    assert!(budget.controlled(b, &obs, None, &timeline).is_err());
    for (value, target) in [(8., 6.), (0., 6.), (8., 5.)] {
        timeline.observe(b, Some(value))?.wait()?;
        budget.controlled(b, &obs, None, &timeline)?.wait()?;
        let actual = budget.read()?.iter().map(|v| v[0]).sum::<f32>();
        assert_eq!(actual, target * 20.);
    }
    timeline.reset();
    timeline.observe(b, None)?.wait()?;
    let mut next = GpuBudget::new(&d, [5, 4])?;
    next.controlled(
        b,
        &obs,
        Some((&budget, Motion::Translation([0.; 2]))),
        &timeline,
    )?
    .wait()?;
    assert_eq!(next.read()?.iter().map(|v| v[0]).sum::<f32>(), 160.);
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn collapsed_positive_mass_invalidates_the_whole_bank() -> Result<()> {
    let ctx = graphics::context()?;
    let d = SamplingDevice::new(&ctx);
    let mut tiles = GpuTiles::new(&d, 1, 16)?;
    for mode in [Table::Grid, Table::Cdf, Table::Alias] {
        let mut table = GpuDistribution::new(&d, [2, 1], mode)?;
        let image = d.upload([2, 1], &[[1e30; 4], [1e-20; 4]])?;
        table.update(&image)?.wait()?;
        tiles.generate(&table, 55, 0)?.wait()?;
        let out = d.read_f32(tiles.output().unwrap())?;
        assert!(
            out.iter().all(|v| v[3] < 0.),
            "{mode:?} silently dropped support: {:?}",
            out[0]
        );
        let ok = d.upload([2, 1], &[[1.; 4]; 2])?;
        table.update(&ok)?.wait()?;
        tiles.generate(&table, 55, 1)?.wait()?;
        assert!(
            d.read_f32(tiles.output().unwrap())?
                .iter()
                .all(|v| v[3] > 0.)
        );
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn validation_reduces_multiple_workgroups_including_the_last_cell() -> Result<()> {
    let ctx = graphics::context()?;
    let d = SamplingDevice::new(&ctx);
    let mut table = GpuDistribution::new(&d, [65, 65], Table::Grid)?;
    let mut weights = vec![[1.; 4]; 65 * 65];
    for tiny in [true, false] {
        weights[65 * 65 - 1][0] = if tiny { 1e-19 } else { 2. };
        table.update(&d.upload([65, 65], &weights)?)?.wait()?;
        assert_eq!(d.read_f32(table.validity().unwrap())?[0][3] > 0., !tiny);
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn dirty_rows_match_full_normalization_and_recover_validity() -> Result<()> {
    let ctx = graphics::context()?;
    let d = SamplingDevice::new(&ctx);
    for size in [[7, 5], [1, 3], [9, 1]] {
        let [w, h] = size;
        let mut grid = GpuDistribution::new(&d, size, Table::Grid)?;
        let mut reference = GpuDistribution::new(&d, size, Table::Grid)?;
        let mut values = vec![[1.; 4]; (w * h) as usize];
        let initial = d.upload(size, &values)?;
        assert!(grid.update_rows(&initial, &initial).is_err());
        grid.update(&initial)?.wait()?;
        for (y, v) in [(h - 1, 0.), (0, -1.), (0, 1.), (h / 2, 5.)] {
            values[(y * w) as usize][0] = v;
            let image = d.upload(size, &values)?;
            let mut mask = vec![[0.; 4]; h as usize];
            mask[y as usize][0] = 1.;
            let flags = d.upload([1, h], &mask)?;
            grid.update_rows(&image, &flags)?.wait()?;
            reference.update(&image)?.wait()?;
            assert_eq!(
                d.read_f32(grid.output().unwrap())?,
                d.read_f32(reference.output().unwrap())?
            );
            assert_eq!(
                d.read_f32(grid.validity().unwrap())?,
                d.read_f32(reference.validity().unwrap())?
            );
        }
    }
    Ok(())
}

#[cfg(any(feature = "dx12", feature = "vulkan"))]
#[test]
fn upload_is_bit_exact_with_padded_rows_and_needs_no_compute_pipeline() -> Result<()> {
    let ctx = graphics::context()?;
    let d = SamplingDevice::new(&ctx);
    ctx.begin_pipeline_capture()?;
    assert!(ctx.begin_pipeline_capture().is_err());
    let pixels = std::array::from_fn::<_, 15, _>(|i| {
        [
            f32::from_bits(i as u32 + 1),
            -0.,
            f32::from_bits(0x7fc0_0001),
            i as f32,
        ]
    });
    assert!(d.upload([3, 4], &pixels).is_err());
    let image = d.upload([3, 5], &pixels)?;
    let plan = ctx.finish_pipeline_capture()?;
    assert!(ctx.finish_pipeline_capture().is_err());
    let manifest: serde_json::Value = serde_json::from_slice(&plan)?;
    assert!(
        manifest["kernels"]
            .as_object()
            .is_some_and(serde_json::Map::is_empty),
        "texture transfers must not trigger a pipeline compile"
    );
    let result = d.read_f32(&image)?;
    assert_eq!(
        bytemuck::cast_slice::<_, u32>(&pixels),
        bytemuck::cast_slice::<_, u32>(&result)
    );
    ctx.check_validation()?;
    Ok(())
}

#[cfg(any(feature = "dx12", feature = "vulkan"))]
#[test]
fn allocation_tracking_follows_owner_and_reports_aligned_bytes() -> Result<()> {
    let ctx = graphics::context()?;
    let tracker = ctx.track_allocations();
    assert!(tracker.snapshot().live.is_empty());
    let tex = ctx.create_texture(17, 19)?;
    let cloned = tex.clone();
    let snap = tracker.snapshot();
    assert_eq!(snap.untracked, 0);
    assert_eq!(snap.live.len(), 1);
    assert_eq!(snap.live[0].extent, [17, 19, 1]);
    assert!(snap.local_bytes >= 17 * 19 * 4);
    assert_eq!(snap.local_bytes, snap.live[0].bytes);
    drop(tex);
    assert_eq!(
        ctx.track_allocations().snapshot().live[0].id,
        snap.live[0].id
    );
    drop(cloned);
    let after = tracker.snapshot();
    assert_eq!(after.local_bytes, 0);
    assert_eq!(after.peak_local_bytes, snap.local_bytes);
    assert!(after.live.is_empty());
    Ok(())
}

#[cfg(any(feature = "dx12", feature = "vulkan"))]
#[test]
fn reusable_grids_preserve_sparse_flags_and_float_payloads() -> Result<()> {
    let ctx = graphics::context()?;
    let d = SamplingDevice::new(&ctx);
    let input = std::array::from_fn::<_, 27, _>(|i| {
        [
            f32::from_bits(i as u32),
            -0.,
            f32::from_bits(0x7fc0_0001),
            i as f32,
        ]
    });
    assert!(d.upload_reusable([3, 8], &input).is_err());
    let tex = d.upload_reusable([3, 9], &input)?;
    for _ in 0..2 {
        let read = d.read_f32(&tex)?;
        assert_eq!(
            bytemuck::cast_slice::<_, u8>(&input),
            bytemuck::cast_slice::<_, u8>(&read)
        );
    }
    Ok(())
}

#[cfg(any(feature = "dx12", feature = "vulkan"))]
#[test]
fn gpu_profile_follows_the_submission_not_the_current_context_setting() -> Result<()> {
    let mut ctx = graphics::context()?;
    let weights = [[1., 0., 0., 1.]; 64];
    let run = |ctx: &tileink::NativeContext| -> Result<_> {
        let device = SamplingDevice::new(ctx);
        let mut table = GpuDistribution::new(&device, [64, 1], Table::Cdf)?;
        let input = device.upload([64, 1], &weights)?;
        let submission = table.update(&input)?;
        Ok((submission, table))
    };
    let (unmarked, baseline) = run(&ctx)?;
    ctx.set_pass_profiling(true)?;
    let (first, profiled) = run(&ctx)?;
    // A skipped read must not put its queries back into a busy pool.
    drop(run(&ctx)?);
    ctx.set_pass_profiling(false)?;
    let (last, _) = run(&ctx)?;
    assert!(last.wait_with_gpu_profile()?.is_none());
    let p = first.wait_with_gpu_profile()?.expect("marked submission");
    assert!(unmarked.wait_with_gpu_profile()?.is_none());
    assert_eq!(p.passes.first().unwrap().name, "setup");
    assert_eq!(p.passes.last().unwrap().name, "finish");
    assert!(
        p.passes
            .iter()
            .any(|pass| pass.grid.is_some() && pass.resources.iter().any(|r| r.write))
    );
    for pass in p.passes {
        if let Some(count) = pass.compute_invocations {
            let size = pass
                .workgroup
                .unwrap()
                .into_iter()
                .map(u64::from)
                .product::<u64>();
            if let Some(grid) = pass.grid {
                assert_eq!(
                    count,
                    size * grid.into_iter().map(u64::from).product::<u64>()
                );
            }
        } else {
            assert!(pass.grid.is_none() || cfg!(feature = "vulkan"));
        }
        if pass.layout.is_none() {
            assert!(pass.compute_invocations.is_none());
        }
        assert!(pass.elapsed <= p.elapsed);
        assert!(pass.logical_gb_per_second().is_none_or(f64::is_finite));
        if pass.barriers == 0 {
            assert!(pass.synchronization.is_zero());
        }
        let mut ids = std::collections::HashSet::new();
        assert!(pass.resources.iter().all(|r| ids.insert(r.index)));
    }
    let d = SamplingDevice::new(&ctx);
    assert_eq!(
        d.read_f32(baseline.output().unwrap())?,
        d.read_f32(profiled.output().unwrap())?
    );
    ctx.check_validation()?;
    Ok(())
}
