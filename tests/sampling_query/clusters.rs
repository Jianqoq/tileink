use super::*;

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
