use super::*;

#[path = "shared_lod.rs"]
mod shared_lod;

#[test]
fn cluster_cutout_rebuilds_on_poses_and_mask_changes() -> Result<()> {
    super::coverage::posed_cutout(RayGeometry::RtxMegaGeometry)
}

#[test]
fn cluster_queries_follow_coarse_and_resident_virtual_pages() -> Result<()> {
    super::preparation::disk_pages(RayGeometry::RtxMegaGeometry)
}

pub(super) fn supported(device: &SamplingDevice, cache: &mut QueryCache) -> bool {
    if device.supports_rtx_mega_geometry() {
        return true;
    }
    assert!(
        cache
            .set_ray_geometry(RayGeometry::RtxMegaGeometry)
            .is_err()
    );
    assert!(
        std::env::var_os("TILEINK_REQUIRE_RTX_MEGA_GEOMETRY").is_none(),
        "missing RTX Mega Geometry support"
    );
    false
}

#[test]
fn native_clusters_preserve_triangle_ids_and_switch_both_directions() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mut cache = QueryCache::new(&d);
    if !supported(&d, &mut cache) {
        return Ok(());
    }
    // Exercise the 64-corner-triplet boundary in the implicit layout
    // independently of the default 128-vertex setting.
    ctx.set_mega_geometry_settings(tileink::scene3d::MegaGeometrySettings {
        cluster_vertices: 192,
        ..Default::default()
    })?;
    let mut corners = Vec::new();
    for i in 0..133 {
        for x in [0., 1., 0.] {
            let mut v = vertices()[0];
            v.position = [i as f32 * 2. + x, f32::from(corners.len() % 3 == 2), 0.];
            corners.push(v);
        }
    }
    let seq: Vec<_> = (0..corners.len() as u32).collect();
    let a = Mesh::new(&ctx, &corners, &seq)?;
    let spatial = a.spatial_ray_variant(&corners, &seq)?;
    corners.reverse();
    let indices = seq.into_iter().rev().collect::<Vec<_>>();
    // Uneven interleaved clusters exercise nonzero local IDs and table bases.
    let labels = (0..133)
        .map(|i| if i == 132 { 77 } else { 2024 + (i % 3) * 7 })
        .collect::<Vec<_>>();
    let b = Mesh::with_ray_clusters(&ctx, &corners, &indices, None, &labels)?;
    assert!(Mesh::with_ray_clusters(&ctx, &corners, &indices, None, &labels[..132]).is_err());
    assert!(Mesh::with_ray_clusters(&ctx, &corners, &indices, None, &[33; 133]).is_err());
    assert!(
        Mesh::with_ray_clusters(&ctx, &corners, &[0, 1, 2].repeat(257), None, &[9; 257]).is_err()
    );
    let tex = ctx.create_texture(1, 1)?;
    let first = LodChain::new(&a);
    let second = LodChain::new(&b);
    let mut scene = layers(&ctx, &first, &tex, &[1., 4.])?;
    scene.set(2, layer(&second, &tex, 2.))?;
    let ids = [0, 63, 64, 65, 127, 128, 132];
    let mut data = ids.map(|i| [i as f32 * 2. + 0.25, 0.25, 0., 0.]).to_vec();
    data.extend([[0., 0., 1., 6.]; 7]);
    let rays = d.upload([7, 2], &data)?;
    let mut q = GpuQueries::new(&d, [7, 1])?;
    for (step, geometry) in [
        RayGeometry::Tileink,
        RayGeometry::RtxMegaGeometry,
        RayGeometry::Tileink,
        RayGeometry::RtxMegaGeometry,
    ]
    .into_iter()
    .enumerate()
    {
        if step >= 2 && d.supports_partitioned_queries() {
            cache.policy.tlas.mode = TlasMode::Partitioned;
        }
        cache.set_ray_geometry(geometry)?;
        let view = scene.queries(&mut cache, |id| QueryFlags {
            mask: if id == 2 { 2 } else { 1 },
            endpoints: false,
        })?;
        assert_eq!(view.ray_geometry(), geometry);
        assert_eq!(
            view.ray_clusters(),
            if geometry == RayGeometry::Tileink {
                0
            } else {
                7
            }
        );
        for (mask, instance, z) in [(1, 1., 1.), (2, 3., 2.)] {
            q.run(view, &rays, mask)?.wait()?;
            let result = d.read_f32(q.texture())?;
            for (i, prim) in ids.into_iter().enumerate() {
                assert_eq!(
                    result[i],
                    [instance, (prim + 1) as f32, z, 1.],
                    "{geometry:?} mask {mask} primitive {prim}"
                );
                assert_eq!(&result[i + 14][..2], &[0.25, 0.25]);
            }
        }
    }
    let split = LodChain::new(&spatial);
    scene.set(0, layer(&split, &tex, 1.))?;
    let view = scene.queries(&mut cache, |_| QueryFlags::default())?;
    q.run(view, &rays, 255)?.wait()?;
    let result = d.read_f32(q.texture())?;
    for (i, prim) in ids.into_iter().enumerate() {
        assert_eq!(result[i], [1., (prim + 1) as f32, 1., 1.]);
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn cluster_templates_only_instantiate_moved_faces_and_keep_unchanged_hits() -> Result<()> {
    use tileink::scene3d::deform::Stream;
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mut cache = QueryCache::new(&d);
    if !supported(&d, &mut cache) {
        return Ok(());
    }
    cache.set_ray_geometry(RayGeometry::RtxMegaGeometry)?;
    // Each group contains non-consecutive triangles. A second placement
    // must reuse the same set of templates and the same packed positions.
    let mut v = Vec::new();
    for i in 0..6 {
        for (x, y) in [(0., 0.), (1., 0.), (0., 1.)] {
            let mut vertex = vertices()[0];
            vertex.position = [i as f32 * 2. + x, y, 0.];
            v.push(vertex);
        }
    }
    let mesh = Mesh::with_ray_clusters(
        &ctx,
        &v,
        &(0..18).collect::<Vec<_>>(),
        None,
        &[8, 3, 7, 8, 3, 7],
    )?;
    let (pose, upload) = Stream::from_evaluated_vertices(&ctx, &v)?;
    upload.wait()?;
    let chain = LodChain::new(&mesh).with_stream(&pose, None)?;
    let tex = ctx.create_texture(1, 1)?;
    let scene = layers(&ctx, &chain, &tex, &[1., 8.])?;
    let mut q = GpuQueries::new(&d, [6, 1])?;
    let mut data: Vec<_> = (0..6)
        .map(|i| [i as f32 * 2. + 0.25, 0.25, 0., 0.])
        .collect();
    data.extend([[0., 0., 1., 15.]; 6]);
    let rays = d.upload([6, 2], &data)?;
    for (step, (groups, dirty)) in [
        (0u32, 3),
        (1 << 3, 1),
        (0, 0),
        ((1 << 1) | (1 << 4), 1),
        (0b111, 3),
        (0, 0),
    ]
    .into_iter()
    .enumerate()
    {
        if step > 0 {
            for (i, vertex) in v.iter_mut().enumerate() {
                if (groups >> (i / 3)) & 1 != 0 {
                    vertex.position[2] += 1.;
                }
                vertex.normal = [0., 1., step as f32];
            }
            pose.update_vertices(&v)?.wait()?;
        }
        let view = scene.queries(&mut cache, |_| QueryFlags::default())?;
        assert_eq!(view.ray_clusters(), 3);
        assert_eq!(
            view.cluster_template_builds(),
            if step == 0 { 3 } else { 0 }
        );
        q.run(view, &rays, 255)?.wait()?;
        assert_eq!(view.read_cluster_updates(&d)?, dirty, "frame {step}");
        let hits = d.read_f32(q.texture())?;
        for i in 0..6 {
            assert_eq!(
                hits[i],
                [1., (i + 1) as f32, 1. + v[i * 3].position[2], 1.],
                "frame {step}"
            );
        }
    }
    let unchanged = scene.queries(&mut cache, |_| QueryFlags::default())?;
    assert_eq!(unchanged.read_cluster_updates(&d)?, 0);
    assert_eq!(unchanged.cluster_template_builds(), 0);
    ctx.check_validation()?;
    Ok(())
}
