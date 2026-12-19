//! Query geometry policy is independent of screen culling and raster LOD.
use super::*;
use tileink::scene3d::{Msaa, pbr};

#[test]
fn distance_policy_keeps_offscreen_geometry_and_selects_a_ray_lod() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let coarse = Mesh::new(&ctx, &vertices(), &[0, 1, 2])?;
    let mut chain = LodChain::new(&mesh);
    chain.push(&coarse, 0.1)?;
    let tex = ctx.create_texture(1, 1)?;
    let scene = layers(&ctx, &chain, &tex, &[4., 50.])?;
    let mut cache = QueryCache::new(&d);
    let mut q = GpuQueries::new(&d, [1, 1])?;
    let rays = d.upload([1, 2], &[[-1., 0., 0., 0.], [0., 0., 1., 100.]])?;
    cache.lod = Some(RayLod {
        max_distance: 10.,
        error_per_meter: 0.1,
        ..Default::default()
    });
    let v = scene.queries(&mut cache, flag)?;
    assert_eq!(v.instance_id(2), None);
    assert_eq!(v.triangle_count(), 1);
    q.run(v, &rays, 255)?.wait()?;
    assert_eq!(d.read_f32(q.texture())?[0][3], 0.);
    cache.lod = None;
    let v = scene.queries(&mut cache, flag)?;
    assert_eq!(v.triangle_count(), 4);
    q.run(v, &rays, 255)?.wait()?;
    assert_eq!(d.read_f32(q.texture())?[0][2], 4.);
    Ok(())
}

#[test]
fn disk_pages_supply_a_complete_coarse_ray_surface() -> Result<()> {
    disk_pages(RayGeometry::Tileink)
}

pub(super) fn disk_pages(geometry: RayGeometry) -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    for y in 0..65u32 {
        for x in 0..65 {
            vertices.push(Vertex {
                position: [x as f32, y as f32, 0.],
                normal: [0., 0., 1.],
                uv: [0.; 2],
            });
            if x < 64 && y < 64 {
                let i = y * 65 + x;
                indices.extend([i, i + 1, i + 66, i, i + 66, i + 65]);
            }
        }
    }
    let m = Mesh::streamed_on_disk(
        &ctx,
        &vertices,
        &indices,
        &vec![pbr::Attributes::default(); vertices.len()],
        0,
        std::env::temp_dir(),
    )?;
    let chain = LodChain::new(&m);
    let (atlas, up) = pbr::Atlas::upload(&ctx, [])?;
    up.wait()?;
    let scene = pbr::Scene {
        instances: &[pbr::Instance {
            geometry: &chain,
            motion_id: 17,
            material: 0,
            model: Mat4::IDENTITY,
        }],
        materials: &[pbr::Material::default()],
        atlas: &atlas,
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    let mut cache = QueryCache::new(&d);
    if geometry == RayGeometry::RtxMegaGeometry && !super::clusters::supported(&d, &mut cache) {
        return Ok(());
    }
    cache.set_ray_geometry(geometry)?;
    cache.lod = Some(RayLod {
        page_budget: 0,
        ..Default::default()
    });
    let rays = d.upload(
        [3, 2],
        &[
            [0.25, 0.4, 2., 0.],
            [31.7, 32.1, 2., 0.],
            [63.3, 63.8, 2., 0.],
            [0., 0., -1., 10.],
            [0., 0., -1., 10.],
            [0., 0., -1., 10.],
        ],
    )?;
    let mut q = GpuQueries::new(&d, [3, 1])?;
    let view = scene.queries(&mut cache, flag)?;
    assert_eq!(view.ray_geometry(), geometry);
    assert_eq!(
        view.ray_clusters() > 0,
        geometry == RayGeometry::RtxMegaGeometry
    );
    assert!(view.triangle_count() < indices.len() as u64 / 3);
    q.run(view, &rays, 255)?.wait()?;
    for hit in &d.read_f32(q.texture())?[..3] {
        assert_eq!(hit[3], 1.);
        assert!((hit[2] - 2.).abs() < 0.0001);
    }
    assert_eq!(
        scene.queries(&mut cache, flag)?.stats().update,
        Update::Unchanged
    );
    // A cold request must submit a complete root cut immediately, then
    // promote it after all finer pages for this depth have arrived.
    cache.lod.as_mut().ok_or("missing ray LOD")?.page_budget = 64 << 20;
    let cold = scene.queries(&mut cache, flag)?;
    assert!(cold.triangle_count() < indices.len() as u64 / 3);
    let start = std::time::Instant::now();
    while scene.queries(&mut cache, flag)?.triangle_count() < indices.len() as u64 / 3 {
        assert!(start.elapsed() < std::time::Duration::from_secs(10));
        std::thread::yield_now();
    }
    q.run(scene.queries(&mut cache, flag)?, &rays, 255)?
        .wait()?;
    assert!(d.read_f32(q.texture())?[..3].iter().all(|r| r[3] == 1.));
    // Multiple requests for the same level in one preparation must share
    // the result, including the complete fallback during a cold request.
    let entries = [1., 10000., 1.].map(|z| pbr::Instance {
        motion_id: u64::from(z != 1.),
        geometry: &chain,
        material: 0,
        model: Mat4::from_translation(Vec3::Z * z),
    });
    let mut entries = entries;
    entries[2].motion_id = 2;
    let mixed = pbr::Scene {
        instances: &entries,
        ..scene
    };
    let mut other = QueryCache::new(&d);
    other.set_ray_geometry(geometry)?;
    other.lod = Some(RayLod {
        page_budget: 64 << 20,
        error_per_meter: 0.0001,
        ..Default::default()
    });
    assert!(mixed.queries(&mut other, flag)?.mesh_count() <= 2);
    assert!(!m.prefetch_exact()?);
    let start = std::time::Instant::now();
    while !m.prefetch_exact()? {
        assert!(start.elapsed() < std::time::Duration::from_secs(10));
        std::thread::yield_now();
    }
    cache.lod = None;
    assert_eq!(
        scene.queries(&mut cache, flag)?.triangle_count(),
        indices.len() as u64 / 3
    );
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn insertion_and_removal_patch_only_changed_slots_and_grow_on_exhaustion() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let mut scene = Scene3D::new(&ctx);
    for id in 1..=32 {
        scene.set(id, layer(&chain, &tex, 9.))?;
    }
    let mut cache = QueryCache::new(&d);
    let mut q = GpuQueries::new(&d, [1, 1])?;
    let rays = d.upload([1, 2], &[[1., 0., 0., 0.], [0., 0., 1., 10.]])?;
    let v = scene.tracked_queries(&mut cache)?;
    let capacity = v.capacity();
    assert!(capacity > 32);
    q.run(v, &rays, 255)?.wait()?;
    scene.set(0, layer(&chain, &tex, 2.))?;
    let v = scene.tracked_queries(&mut cache)?;
    assert_eq!(v.stats().instance_writes, 1);
    assert_eq!(v.stats().checked_instances, 1);
    assert_eq!(v.stats().update, Update::Refit);
    q.run(v, &rays, 255)?.wait()?;
    assert_eq!(
        v.instance_id(d.read_f32(q.texture())?[0][0] as u32),
        Some(0)
    );
    scene.remove(3);
    let v = scene.tracked_queries(&mut cache)?;
    assert_eq!(v.stats().instance_writes, 2);
    assert_eq!(v.stats().checked_instances, 1);
    assert_eq!(v.stats().update, Update::Refit);
    q.run(v, &rays, 255)?.wait()?;
    assert_eq!(
        v.instance_id(d.read_f32(q.texture())?[0][0] as u32),
        Some(0)
    );
    scene.set(0, layer(&chain, &tex, 3.))?;
    let v = scene.tracked_queries(&mut cache)?;
    assert_eq!(v.stats().checked_instances, 1);
    q.run(v, &rays, 255)?.wait()?;
    assert_eq!(d.read_f32(q.texture())?[0][2], 3.);
    assert_eq!(
        scene.tracked_queries(&mut cache)?.stats().checked_instances,
        0
    );
    for id in 33..=capacity + 1 {
        scene.set(id as u64, layer(&chain, &tex, 8.))?;
    }
    let v = scene.tracked_queries(&mut cache)?;
    assert!(v.capacity() > capacity);
    assert_eq!(v.stats().update, Update::Rebuild);
    q.run(v, &rays, 255)?.wait()?;
    cache.policy.growth = Growth::Exact;
    cache.policy.min_capacity = 64;
    let v = scene.tracked_queries(&mut cache)?;
    assert_eq!(v.capacity(), 64);
    q.run(v, &rays, 255)?.wait()?;
    cache.policy.growth = Growth::Percent(100);
    for id in 65..=110 {
        scene.set(id, layer(&chain, &tex, 8.))?;
    }
    let v = scene.tracked_queries(&mut cache)?;
    assert_eq!(v.capacity(), 128);
    q.run(v, &rays, 255)?.wait()?;
    Ok(())
}

#[test]
fn masked_triangle_uses_material_uv_and_blend_policy_before_committing() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mut quad = vertices();
    for v in &mut quad {
        v.uv = [0.5 + v.position[0] / 8., 0.5];
    }
    let mesh = Mesh::new(&ctx, &quad, QUAD)?;
    let chain = LodChain::new(&mesh);
    let (atlas, up) = pbr::Atlas::upload(&ctx, [([2, 1], &[0, 0, 0, 0, 255, 255, 255, 255][..])])?;
    up.wait()?;
    let instances = [0, 1].map(|i| pbr::Instance {
        motion_id: i as u64,
        material: i,
        geometry: &chain,
        model: Mat4::from_translation(Vec3::Z * (i + 1) as f32),
    });
    let mut cache = QueryCache::new(&d);
    let rays = d.upload(
        [2, 2],
        &[
            [-2., 0., 0., 0.],
            [2., 0., 0., 0.],
            [0., 0., 1., 10.],
            [0., 0., 1., 10.],
        ],
    )?;
    let mut q = GpuQueries::new(&d, [2, 1])?;
    for (offset, blend, alpha, expected) in [
        (0., false, 1., [2., 1.]),
        (0.5, false, 1., [1., 2.]),
        (0., true, 0.4, [2., 2.]),
        (0., true, 0.5, [2., 1.]),
    ] {
        let mut mask = pbr::Material::default();
        mask.color[3] = alpha;
        mask.cutoff = (!blend).then_some(0.5);
        mask.blend = blend;
        mask.maps[0] = Some(pbr::Map {
            image: 0,
            uv: 0,
            address: [tileink::scene3d::AddressMode::Repeat; 2],
            nearest: true,
            minification: pbr::Minification::default(),
            offset: [offset, 0.],
            scale: [1.; 2],
            rotation: 0.,
        });
        let scene = pbr::Scene {
            instances: &instances,
            materials: &[mask, pbr::Material::default()],
            atlas: &atlas,
            msaa: Msaa::Off,
            max_error_pixels: 0.,
            max_transparent_layers: 1,
        };
        let v = scene.queries(&mut cache, flag)?;
        q.run(v, &rays, 255)?.wait()?;
        let hits = d.read_f32(q.texture())?;
        assert_eq!([hits[0][2], hits[1][2]], expected);
    }
    Ok(())
}

#[test]
fn history_survives_remote_motion_but_not_endpoint_edits_or_skipped_versions() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let mut scene = layers(&ctx, &chain, &tex, &[0.5, -2., 3.])?;
    let mut cache = QueryCache::new(&d);
    let mut sampler = GpuSceneSampler::new(&d, [13, 9], Settings::new(Strategy::Direct), 1)?;
    sampler
        .run(scene.queries(&mut cache, flag)?, frame(0))?
        .wait()?;
    scene.set(2, layer(&chain, &tex, 4.))?;
    sampler
        .run(scene.queries(&mut cache, flag)?, frame(1))?
        .wait()?;
    assert!(sampler.read()?.iter().any(|x| x.age > 0));
    scene.set(1, layer(&chain, &tex, -1.9))?;
    sampler
        .run(scene.queries(&mut cache, flag)?, frame(2))?
        .wait()?;
    assert!(sampler.read()?.iter().all(|x| x.age == 0));
    let mut q = GpuQueries::new(&d, [1, 1])?;
    let rays = d.upload([1, 2], &[[1., 0., 0., 0.], [0., 0., 1., 10.]])?;
    for z in [5., 6.] {
        scene.set(2, layer(&chain, &tex, z))?;
        q.run(scene.queries(&mut cache, flag)?, &rays, 255)?
            .wait()?;
    }
    sampler
        .run(scene.queries(&mut cache, flag)?, frame(3))?
        .wait()?;
    assert!(sampler.read()?.iter().all(|x| x.age == 0));
    Ok(())
}

#[test]
fn borrowed_edits_validate_duplicates_and_removed_slots_do_not_hit() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let (atlas, up) = pbr::Atlas::upload(&ctx, [])?;
    up.wait()?;
    let mut cache = QueryCache::new(&d);
    let mut q = GpuQueries::new(&d, [1, 1])?;
    let rays = d.upload([1, 2], &[[1., 0., 0., 0.], [0., 0., 1., 10.]])?;
    for (n, duplicate, z) in [
        (5, false, 4.),
        (6, true, 0.),
        (6, false, 2.),
        (5, false, 4.),
    ] {
        let items = (0..n)
            .map(|i| pbr::Instance {
                motion_id: if duplicate && i == 5 { 0 } else { i },
                material: 0,
                geometry: &chain,
                model: Mat4::from_translation(Vec3::Z * if i == 5 { 2. } else { 4. }),
            })
            .collect::<Vec<_>>();
        let scene = pbr::Scene {
            instances: &items,
            materials: &[pbr::Material::default()],
            atlas: &atlas,
            msaa: Msaa::Off,
            max_error_pixels: 0.,
            max_transparent_layers: 1,
        };
        let result = scene.queries(&mut cache, |_| QueryFlags::default());
        if duplicate {
            assert!(result.is_err());
            continue;
        }
        let v = result?;
        q.run(v, &rays, 255)?.wait()?;
        assert_eq!(d.read_f32(q.texture())?[0][2], z);
    }
    Ok(())
}

#[test]
fn journal_overflow_and_switching_scene_preserve_independent_readers() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let mut first = layers(&ctx, &chain, &tex, &[2., 5.])?;
    let second = layers(&ctx, &chain, &tex, &[4., 6.])?;
    let mut a = QueryCache::new(&d);
    let mut b = QueryCache::new(&d);
    let mut q = GpuQueries::new(&d, [1, 1])?;
    let rays = d.upload([1, 2], &[[1., 0., 0., 0.], [0., 0., 1., 10.]])?;
    a.policy.max_changed_fraction = f32::NAN;
    assert!(first.tracked_queries(&mut a).is_err());
    a.policy.max_changed_fraction = 1.;
    for c in [&mut a, &mut b] {
        q.run(first.tracked_queries(c)?, &rays, 255)?.wait()?;
    }
    first.set(0, layer(&chain, &tex, 3.))?;
    for _ in 0..4096 {
        first.set(1, layer(&chain, &tex, 5.))?;
    }
    for c in [&mut a, &mut b] {
        q.run(first.tracked_queries(c)?, &rays, 255)?.wait()?;
        assert_eq!(d.read_f32(q.texture())?[0][2], 3.);
    }
    q.run(second.tracked_queries(&mut b)?, &rays, 255)?.wait()?;
    assert_eq!(d.read_f32(q.texture())?[0][2], 4.);
    assert_eq!(first.tracked_queries(&mut a)?.stats().checked_instances, 0);
    Ok(())
}

#[test]
fn segment_transmittance_multiplies_each_blended_layer_once() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let (atlas, up) = pbr::Atlas::upload(&ctx, [])?;
    up.wait()?;
    let instances = [0, 1, 2].map(|i| pbr::Instance {
        motion_id: i as u64,
        material: i,
        geometry: &chain,
        model: Mat4::from_translation(Vec3::Z * (i + 1) as f32),
    });
    let mut materials = [0.4, 0.5, 1.0].map(|alpha| pbr::Material {
        blend: true,
        color: [1., 1., 1., alpha],
        ..Default::default()
    });
    materials[2].blend = false;
    let scene = pbr::Scene {
        instances: &instances,
        materials: &materials,
        atlas: &atlas,
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    let mut q = GpuQueries::new(&d, [5, 1])?;
    let rays = d.upload(
        [5, 2],
        &[
            [1., 0., 0., 0.],
            [1., 0., 0., 1.],
            [1., 0., 0., 0.],
            [1., 0., 0., 0.],
            [1., 0., 0., 4.],
            [0., 0., 1., 3.],
            [0., 0., 1., 3.],
            [0., 0., 1., 1.],
            [0., 0., 1., 4.],
            [0., 0., 1., 1.],
        ],
    )?;
    let mut cache = QueryCache::new(&d);
    for mode in [TlasMode::Standard, TlasMode::Partitioned] {
        if mode == TlasMode::Partitioned && !d.supports_partitioned_queries() {
            continue;
        }
        cache.policy.tlas.mode = mode;
        let v = scene.queries(&mut cache, flag)?;
        q.transmittance(v, &rays, 255)?.wait()?;
        let out = d.read_f32(q.texture())?;
        for (row, expected) in out.iter().zip([0.3, 0.5, 1., 0.]) {
            assert!(
                (row[0] - expected).abs() < 0.0001,
                "{row:?} expected {expected}"
            );
        }
        assert_eq!(out[4][3], -1.);
    }
    Ok(())
}

#[test]
fn queries_reject_missing_material_on_warm_cache() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let (atlas, up) = pbr::Atlas::upload(&ctx, [])?;
    up.wait()?;
    let scene = pbr::Scene {
        instances: &[pbr::Instance {
            geometry: &chain,
            material: 0,
            motion_id: 0,
            model: Mat4::IDENTITY,
        }],
        materials: &[pbr::Material::default()],
        atlas: &atlas,
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    let mut cache = QueryCache::new(&d);
    scene.queries(&mut cache, flag)?;
    assert!(
        pbr::Scene {
            materials: &[],
            ..scene
        }
        .queries(&mut cache, flag)
        .is_err()
    );
    Ok(())
}
