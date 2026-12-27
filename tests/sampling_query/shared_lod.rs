//! A tessellated sheet seen directly and by secondary rays outside the camera.
use super::*;
use tileink::scene3d::{Msaa, Renderer3D, View, deform::Stream, pbr};

fn distant_view() -> View {
    View {
        camera: Mat4::from_translation(Vec3::new(0., 0., -7.)),
        ..View::default()
    }
}

fn sheet(n: u32) -> (Vec<Vertex>, Vec<u32>) {
    let mut v = Vec::new();
    let mut ids = Vec::new();
    for y in 0..=n {
        for x in 0..=n {
            v.push(Vertex {
                position: [
                    x as f32 * 2. / n as f32 - 1.,
                    y as f32 * 2. / n as f32 - 1.,
                    0.,
                ],
                normal: [0., 0., 1.],
                uv: [x as f32 / n as f32, y as f32 / n as f32],
            });
            if x < n && y < n {
                let i = y * (n + 1) + x;
                ids.extend([i, i + 1, i + n + 2, i, i + n + 2, i + n + 1]);
            }
        }
    }
    (v, ids)
}

#[test]
fn fixed_clusters_and_exact_continuous_sources_share_one_tlas() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mut cache = QueryCache::new(&d);
    if !supported(&d, &mut cache) {
        return Ok(());
    }
    let (v, indices) = sheet(64);
    let full = Mesh::with_continuous_lod(&ctx, &v, &indices, None)?;
    let native = Mesh::with_spatial_ray_clusters(&ctx, &v, &indices, None)?;
    let first = LodChain::new(&full);
    let second = LodChain::new(&native);
    let tex = ctx.create_texture(1, 1)?;
    let mut scene = layers(&ctx, &first, &tex, &[1.])?;
    let mut query = GpuQueries::new(&d, [1, 1])?;
    let rays = d.upload([1, 2], &[[0.107, 0.213, 0., 0.], [0., 0., 1., 5.]])?;
    cache.set_ray_geometry(RayGeometry::RtxMegaGeometry)?;
    let one = scene.queries(&mut cache, |_| QueryFlags::default())?;
    let count = one.ray_clusters();
    assert!(count > 1);
    let before = one.acceleration_bytes().scratch;
    query.run(one, &rays, 255)?.wait()?;
    let hit = d.read_f32(query.texture())?[0];
    assert_eq!(hit[3], 1.);
    assert!(
        one.acceleration_bytes().scratch < before,
        "static CLAS positions outlived the build"
    );
    scene.set(1, layer(&second, &tex, 2.))?;
    let mixed = scene.queries(&mut cache, |id| QueryFlags {
        mask: if id == 1 { 2 } else { 1 },
        endpoints: false,
    })?;
    assert_eq!(mixed.ray_geometry(), RayGeometry::RtxMegaGeometry);
    // The first placement is the ordinary full BLAS. Count only the
    // spatial CLAS on the second one, even when the input order changes.
    assert_eq!(mixed.ray_clusters(), count);
    for (mask, instance, depth) in [(1, 1., 1.), (2, 2., 2.)] {
        query.run(mixed, &rays, mask)?.wait()?;
        assert_eq!(
            d.read_f32(query.texture())?[0],
            [instance, hit[1], depth, 1.]
        );
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn changing_the_first_lod_does_not_reupload_other_instances() -> Result<()> {
    let Some((ctx, device)) = device()? else {
        return Ok(());
    };
    let mut cache = QueryCache::new(&device);
    let make_mesh = |z| {
        let (mut vertices, indices) = sheet(16);
        for vertex in &mut vertices {
            vertex.position[2] = z;
        }
        Mesh::with_continuous_lod(&ctx, &vertices, &indices, None)
    };
    let base = make_mesh(0.)?;
    let alternate = make_mesh(0.25)?;
    let end = make_mesh(0.5)?;
    let base = LodChain::new(&base);
    let alternate = LodChain::new(&alternate);
    let end = LodChain::new(&end);
    let tex = ctx.create_texture(1, 1)?;
    let mut scene = layers(&ctx, &base, &tex, &[2.; 32])?;
    scene.set(0, layer(&base, &tex, 1.))?;
    scene.set(31, layer(&end, &tex, 3.))?;
    let rays = device.upload([1, 2], &[[0.107, 0.213, 0., 0.], [0., 0., 1., 5.]])?;
    let mut query = GpuQueries::new(&device, [1, 1])?;
    // The first occurrence of each mesh changes. Only placement 0 needs
    // a new mesh, even when a slot disappears on the return trip.
    for (step, (geometry, z)) in [(&base, 1.), (&alternate, 1.25), (&base, 1.)]
        .into_iter()
        .enumerate()
    {
        scene.set(0, layer(geometry, &tex, 1.))?;
        let view = scene.queries(&mut cache, |id| QueryFlags {
            mask: match id {
                0 => 1,
                31 => 4,
                _ => 2,
            },
            endpoints: false,
        })?;
        if step > 0 {
            let stats = view.stats();
            // Unused TLAS slots carry a masked reference to the first
            // placement's BLAS, so those references must also follow it.
            let padding = view.capacity() - 32;
            assert_eq!(stats.instance_writes, 1 + padding);
            assert!(stats.upload_bytes < 256, "{stats:?}");
        }
        for (mask, depth) in [(1, z), (2, 2.), (4, 3.5)] {
            query.run(view, &rays, mask)?.wait()?;
            let hit = device.read_f32(query.texture())?[0];
            assert_eq!(hit[3], 1.);
            assert!((hit[2] - depth).abs() < 1e-5, "{hit:?}");
        }
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn mega_geometry_pool_pressure_releases_only_idle_resources() -> Result<()> {
    use tileink::scene3d::MegaGeometrySettings;
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    if !supported(&d, &mut QueryCache::new(&d)) {
        return Ok(());
    }
    let config = MegaGeometrySettings {
        cluster_triangles: 63,
        cluster_vertices: 47,
        cluster_group_size: 8,
        node_width: 3,
        ..Default::default()
    };
    ctx.set_mega_geometry_settings(config)?;
    let copy = ctx.clone();
    assert!(
        copy.set_mega_geometry_settings(MegaGeometrySettings {
            node_width: 1,
            ..config
        })
        .is_err()
    );
    assert_eq!(ctx.mega_geometry_settings(), config);
    let (v, ids) = sheet(64);
    let mesh = Mesh::with_continuous_lod(&ctx, &v, &ids, None)?;
    let chain = LodChain::new(&mesh);
    let (atlas, up) = pbr::Atlas::upload(&ctx, [])?;
    up.wait()?;
    let target = ctx.create_texture(64, 64)?;
    assert_eq!(
        copy.mega_geometry_usage(),
        tileink::scene3d::MegaGeometryUsage::default()
    );
    let mut renderer = Renderer3D::new(&copy);
    let settings = pbr::RaySettings {
        geometry: RayGeometry::RtxMegaGeometry,
        mode: TransportMode::Path,
        bounces: 1,
        ..Default::default()
    };
    let mut scene = pbr::Scene {
        atlas: &atlas,
        instances: &[pbr::Instance {
            geometry: &chain,
            motion_id: 1,
            model: Mat4::IDENTITY,
            material: 0,
        }],
        materials: &[pbr::Material {
            metallic: 0.,
            double_sided: true,
            ..Default::default()
        }],
        msaa: Msaa::Off,
        max_error_pixels: config.lod_error_pixels,
        max_transparent_layers: 1,
    };
    let mut coarse = 0;
    for (step, (clas_pool_mib, geometry_pool_mib, exact)) in [
        (2048, 2048, false),
        (0, 2048, true),
        (2048, 2048, false),
        (2048, 0, true),
        (0, 0, false),
    ]
    .into_iter()
    .enumerate()
    {
        ctx.set_mega_geometry_settings(MegaGeometrySettings {
            clas_pool_mib,
            geometry_pool_mib,
            ..config
        })?;
        scene.max_error_pixels = if exact {
            1e-12
        } else {
            config.lod_error_pixels
        };
        let stats = scene
            .render_rays(
                &mut renderer,
                &target,
                [64, 64],
                distant_view(),
                settings,
                &[],
            )?
            .wait()?;
        let usage = ctx.mega_geometry_usage();
        assert!(usage.clas_bytes > 0 && usage.geometry_bytes > 0);
        assert_eq!(stats.simplified, usize::from(!exact));
        if exact {
            assert_eq!(stats.triangles, ids.len() as u64 / 3);
            assert_eq!(stats.lod_acceleration_bytes, 0);
            assert_eq!(stats.resident_bytes > 0, step == 1);
        } else {
            if step == 0 {
                coarse = stats.triangles;
            }
            assert_eq!(stats.triangles, coarse);
            assert_eq!(stats.page_upload_bytes > 0, step != 2);
            assert!(renderer.ray_scene().unwrap().stats().mesh_builds > 0);
        }
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn shared_detail_preserves_secondary_hits_and_obeys_residency() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let (v, ids) = sheet(64);
    let full = ids.len() as u64 / 3;
    let attrs = vec![pbr::Attributes::default(); v.len()];
    let mesh = Mesh::with_continuous_lod(&ctx, &v, &ids, Some(&attrs))?;
    let chain = LodChain::new(&mesh);
    let (atlas, up) = pbr::Atlas::upload(&ctx, [])?;
    up.wait()?;
    let size = [64, 64];
    let target = ctx.create_texture(size[0], size[1])?;
    let mut query = GpuQueries::new(&d, [4, 1])?;
    // Interior, off-camera from either side, and a shadow segment too short
    // to reach the off-camera sheet. None lie on grid edges or diagonals.
    let rays = d.upload(
        [4, 2],
        &[
            [0.10, 0.21, 2., 0.],
            [8.10, 0.21, -2., 0.],
            [8.10, 0.21, 2., 0.],
            [8.10, 0.21, 2., 0.],
            [0., 0., -1., 5.],
            [0., 0., 1., 5.],
            [0., 0., -1., 5.],
            [0., 0., -1., 1.],
        ],
    )?;
    for geometry in [RayGeometry::Tileink, RayGeometry::RtxMegaGeometry] {
        if geometry == RayGeometry::RtxMegaGeometry && !supported(&d, &mut QueryCache::new(&d)) {
            continue;
        }
        let mut renderer = Renderer3D::new(&ctx);
        let settings = pbr::RaySettings {
            geometry,
            mode: TransportMode::Path,

            bounces: 2,
            ..Default::default()
        };
        let instances = [0., 8.].map(|x| pbr::Instance {
            geometry: &chain,
            motion_id: 1 + x as u64,
            model: Mat4::from_translation(Vec3::X * x),
            material: 0,
        });
        let materials = [pbr::Material {
            metallic: 0.,
            double_sided: true,
            ..Default::default()
        }];
        let mut scene = pbr::Scene {
            atlas: &atlas,
            instances: &instances,
            materials: &materials,
            msaa: Msaa::Off,
            max_error_pixels: 0.25,
            max_transparent_layers: 1,
        };
        let view = distant_view();
        let raster = scene
            .render(&mut renderer, &target, size, view, pbr::Scenery::default())?
            .wait()?;
        assert_eq!(raster.simplified, 1);
        assert!(raster.virtual_pages > 0 && raster.page_upload_bytes > 0);
        let mut reduced = 0;
        for (step, threshold) in [0.25, 1e-12, 0.25, 1e-12, 0.25, 0.].into_iter().enumerate() {
            if step == 3 {
                // Enough for the raster page, not for its ray acceleration.
                // A common budget must evict both when this page goes idle.
                renderer.set_lod_cache_budget(raster.resident_bytes);
            } else if step == 4 {
                renderer.set_lod_cache_budget(0);
            }
            scene.max_error_pixels = threshold;
            let stats = scene
                .render_rays(&mut renderer, &target, size, view, settings, &[])?
                .wait()?;
            let snapshot = renderer.ray_scene().unwrap();
            assert_eq!(snapshot.triangle_count(), stats.triangles);
            assert_eq!(snapshot.ray_geometry(), geometry);
            let extended = geometry == RayGeometry::RtxMegaGeometry;
            assert_eq!(
                stats.page_upload_bytes > 0,
                step == 4 || (step == 0 && extended)
            );
            if step == 0 && extended {
                // Switching from a raster-only page adds just the CLAS index
                // stream. Retain the original compact vertex buffer.
                let old_indices = (stats.triangles - full) * 3 * 4;
                assert_eq!(
                    stats.resident_bytes - stats.page_upload_bytes,
                    raster.resident_bytes - old_indices,
                    "reusing the compact vertices must release the old index stream"
                );
            }
            assert_eq!(stats.lod_acceleration_bytes > 0, matches!(step, 0..=2 | 4));
            if step == 2 {
                assert_eq!(snapshot.stats().mesh_builds, 0, "retained ray page");
            } else if step == 4 {
                assert_eq!(snapshot.stats().mesh_builds, raster.virtual_pages);
            }
            if threshold == 0.25 {
                assert_eq!(stats.simplified, 1);
                assert!(stats.triangles > full && stats.triangles < full * 2);
                if step == 0 {
                    reduced = stats.triangles;
                }
                assert_eq!(stats.triangles, reduced);
                if extended {
                    assert!(stats.resident_bytes > raster.resident_bytes);
                } else {
                    assert_eq!(stats.resident_bytes, raster.resident_bytes);
                }
                assert_eq!(stats.virtual_pages, raster.virtual_pages);
            } else {
                assert_eq!(stats.simplified, 0);
                assert_eq!(stats.triangles, full * 2);
                assert_eq!(stats.resident_bytes > 0, step == 1);
            }
            query.run(snapshot, &rays, 255)?.wait()?;
            let hits = d.read_f32(query.texture())?;
            for (hit, id) in hits.iter().zip([1, 9, 9]) {
                assert_eq!(snapshot.instance_id(hit[0] as u32), Some(id));
                assert!((hit[2] - 2.).abs() < 1e-5 && hit[3] == 1.);
            }
            assert_eq!(hits[3][3], 0.);
            if step < 2 {
                // Both a reduced cut and an all-exact choice depend on the view.
                assert!(renderer.can_render_ray_poses(view));
                assert!(!renderer.can_render_ray_poses(View::default()));
                let zoom = View {
                    vertical_fov: view.vertical_fov * 0.75,
                    ..view
                };
                assert!(!renderer.can_render_ray_poses(zoom));
                let retained = renderer.render_ray_poses(&target, view, &[])?.wait()?;
                assert_eq!(retained.triangles, stats.triangles);
                assert_eq!(retained.simplified, stats.simplified);
                assert_eq!(retained.virtual_pages, stats.virtual_pages);
                assert_eq!(retained.resident_bytes, stats.resident_bytes);
                assert_eq!(
                    retained.lod_acceleration_bytes,
                    stats.lod_acceleration_bytes
                );
                assert_eq!(retained.page_upload_bytes, 0);
                let cached = renderer.ray_scene().unwrap();
                query.run(cached, &rays, 255)?.wait()?;
                assert_eq!(d.read_f32(query.texture())?, hits);
            }
        }
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn posed_lod_unions_instance_requirements_and_rejects_broken_welds() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    if !supported(&d, &mut QueryCache::new(&d)) {
        return Ok(());
    }
    let (mut v, mut ids) = sheet(64);
    let i = ids[3] as usize;
    ids[3] = v.len() as u32;
    v.push(v[i]);
    let mesh = Mesh::with_continuous_lod(&ctx, &v, &ids, None)?;
    let (pose, up) = Stream::from_lod_vertices(&mesh, &v)?;
    up.wait()?;
    let chain = LodChain::new(&mesh).with_stream(&pose, None)?;
    let (atlas, up) = pbr::Atlas::upload(&ctx, [])?;
    up.wait()?;
    let mut renderer = Renderer3D::new(&ctx);
    let size = [64, 64];
    let target = ctx.create_texture(size[0], size[1])?;
    let settings = pbr::RaySettings {
        geometry: RayGeometry::RtxMegaGeometry,
        mode: TransportMode::Path,

        bounces: 2,
        ..Default::default()
    };
    let full = 2 * ids.len() as u64 / 3;
    let mut reduced = 0;
    for (step, x) in [8., 0.2, 0.2, 0.2, 0.2, 0.2].into_iter().enumerate() {
        if step == 2 {
            for p in &mut v {
                p.position[2] += 0.125;
            }
        }
        if step >= 2 {
            v.last_mut().unwrap().normal = if step == 3 {
                [1., 0., 0.]
            } else {
                [0., 0., 1.]
            };
            pose.update_vertices(&v)?.wait()?;
        }
        let scene = pbr::Scene {
            atlas: &atlas,
            msaa: Msaa::Off,
            max_error_pixels: 0.25,
            max_transparent_layers: 1,
            materials: &[
                pbr::Material {
                    metallic: 0.,
                    ..Default::default()
                },
                pbr::Material {
                    metallic: 1.,
                    ..Default::default()
                },
            ],
            instances: &[
                pbr::Instance {
                    geometry: &chain,
                    motion_id: 5,
                    model: Mat4::IDENTITY,
                    material: 0,
                },
                pbr::Instance {
                    geometry: &chain,
                    motion_id: 6,
                    model: Mat4::from_translation(Vec3::new(x, 0., -0.5)),
                    material: usize::from(step == 5),
                },
            ],
        };
        let stats = scene
            .render_rays(&mut renderer, &target, size, distant_view(), settings, &[])?
            .wait()?;
        let snapshot = renderer.ray_scene().unwrap();
        assert_eq!(snapshot.mesh_count(), 1);
        if matches!(step, 0 | 3 | 5) {
            assert_eq!(stats.triangles, full);
            assert_eq!(stats.simplified, 0);
        } else {
            if step == 1 {
                reduced = stats.triangles;
                assert_eq!(
                    stats.resident_bytes - stats.page_upload_bytes,
                    std::mem::size_of_val(v.as_slice()) as u64,
                    "a posed cut must reuse just the original bind vertices"
                );
            }
            assert_eq!(stats.simplified, 2, "step {step}");
            assert_eq!(stats.triangles, reduced);
            assert!(stats.triangles < full);
        }
        if step == 2 {
            assert_eq!(snapshot.cluster_template_builds(), 0);
        }
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn alias_membership_rebuilds_only_the_top_when_capacity_fits() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    if !supported(&d, &mut QueryCache::new(&d)) {
        return Ok(());
    }
    let (v, ids) = sheet(192);
    let mesh = Mesh::with_continuous_lod(&ctx, &v, &ids, None)?;
    let chain = LodChain::new(&mesh);
    let (v, ids) = sheet(1);
    let fixed = Mesh::with_spatial_ray_clusters(&ctx, &v, &ids, None)?;
    let fixed = LodChain::new(&fixed);
    // Extra placements supply spare TLAS slots. Switching a cut should
    // not re-upload their matrices or force their BLAS to be rebuilt.
    let mut instances = vec![pbr::Instance {
        geometry: &chain,
        motion_id: u64::MAX,
        model: Mat4::IDENTITY,
        material: 0,
    }];
    instances.extend((0..256).map(|i| pbr::Instance {
        geometry: &fixed,
        motion_id: i,
        model: Mat4::from_translation(Vec3::new(10. + 3. * i as f32, 0., 0.)),
        material: 0,
    }));
    let (atlas, upload) = pbr::Atlas::upload(&ctx, [])?;
    upload.wait()?;
    let mut renderer = Renderer3D::new(&ctx);
    let target = ctx.create_texture(64, 64)?;
    let settings = pbr::RaySettings {
        geometry: RayGeometry::RtxMegaGeometry,
        mode: TransportMode::Path,
        bounces: 2,
        ..Default::default()
    };
    let mut capacity = 0;
    for (step, error) in [0., 0.08, 0.08, 0.].into_iter().enumerate() {
        let scene = pbr::Scene {
            atlas: &atlas,
            msaa: Msaa::Off,
            max_error_pixels: error,
            max_transparent_layers: 1,
            materials: &[pbr::Material {
                metallic: 0.,
                double_sided: true,
                ..Default::default()
            }],
            instances: &instances,
        };
        let frame = scene
            .render_rays(
                &mut renderer,
                &target,
                [64, 64],
                distant_view(),
                settings,
                &[],
            )?
            .wait()?;
        let view = renderer.ray_scene().unwrap();
        if step == 0 {
            capacity = view.capacity();
            continue;
        }
        let stats = view.stats();
        assert_eq!(view.capacity(), capacity);
        if error > 0. {
            assert!(view.mesh_count() > 2, "pages = {}", frame.virtual_pages);
            assert_eq!(view.instance_id(instances.len() as u32 + 1), Some(u64::MAX));
        }
        if step == 2 {
            assert_eq!(stats.update, Update::Unchanged);
            assert_eq!(stats.instance_writes, 0);
        } else {
            assert_eq!(stats.update, Update::Rebuild);
            assert!(stats.mesh_builds < view.mesh_count(), "{stats:?}");
            assert!(stats.instance_writes < instances.len(), "{stats:?}");
            assert!(stats.upload_bytes < instances.len() * 80, "{stats:?}");
        }
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn changing_page_count_preserves_source_motion_but_new_mesh_resets() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    if !supported(&d, &mut QueryCache::new(&d)) {
        return Ok(());
    }
    let (v, ids) = sheet(192);
    let mesh = Mesh::with_continuous_lod(&ctx, &v, &ids, None)?;
    let replacement = Mesh::with_continuous_lod(&ctx, &v, &ids, None)?;
    let (atlas, up) = pbr::Atlas::upload(&ctx, [])?;
    up.wait()?;
    let mut renderer = Renderer3D::new(&ctx);
    let mut visibility = GpuVisibility::new(&d, [16, 16])?;
    visibility.enable_secondary_motion();
    let size = [64, 64];
    let target = ctx.create_texture(size[0], size[1])?;
    let settings = pbr::RaySettings {
        geometry: RayGeometry::RtxMegaGeometry,
        mode: TransportMode::Path,

        bounces: 2,
        ..Default::default()
    };
    let mut previous = 0.;
    for (step, (x, error)) in [
        (0., 0.),
        (0.025, 0.08),
        (0., 0.08),
        (-0.025, 0.),
        (0., 0.08),
        (0.025, 0.08),
    ]
    .into_iter()
    .enumerate()
    {
        let chain = LodChain::new(if step < 5 { &mesh } else { &replacement });
        let scene = pbr::Scene {
            atlas: &atlas,
            msaa: Msaa::Off,
            max_error_pixels: error,
            max_transparent_layers: 1,
            materials: &[pbr::Material {
                metallic: 0.,
                double_sided: true,
                ..Default::default()
            }],
            instances: &[pbr::Instance {
                geometry: &chain,
                motion_id: u64::MAX,
                model: Mat4::from_translation(Vec3::new(x, 0., 0.5)),
                material: 0,
            }],
        };
        let stats = scene
            .render_rays(&mut renderer, &target, size, distant_view(), settings, &[])?
            .wait()?;
        let snapshot = renderer.ray_scene().unwrap();
        if error > 0. {
            assert!(
                stats.virtual_pages > 1,
                "expected multiple pages, got {}",
                stats.virtual_pages
            );
            assert_eq!(snapshot.mesh_count(), stats.virtual_pages);
            for i in 1..=stats.virtual_pages as u32 {
                assert_eq!(snapshot.instance_id(i), Some(u64::MAX));
            }
        } else {
            assert_eq!(snapshot.mesh_count(), 1);
        }
        visibility.run(snapshot, PrimaryCamera::default())?.wait()?;
        let values = d.read_f32(visibility.hits())?;
        let expected = if step == 5 { 0. } else { 8. * (previous - x) };
        for pixel in 0..256 {
            let mv = values[512 + pixel];
            assert!(
                (mv[0] - expected).abs() < 0.0001 && mv[1].abs() < 0.0001,
                "step {step}, pixel {pixel}, expected {expected}, motion {mv:?}"
            );
        }
        previous = x;
    }
    ctx.check_validation()?;
    Ok(())
}
