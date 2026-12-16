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
        split.policy.tlas.mode = TlasMode::Auto;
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
            4 => split.policy.tlas.mode = TlasMode::Standard,
            5 => {
                split.policy.tlas.mode = TlasMode::Auto;
                split.policy.tlas.auto_min_instances = 100;
            }
            6 => {
                split.policy.max_refits = 0;
                scene.set(2, at(10., 0.25))?;
            }
            7 => split.policy.min_capacity = 600,
            8 => split.policy.tlas.auto_min_instances = 1000,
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
    cache.policy.tlas.auto_min_instances = 1;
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
