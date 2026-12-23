//! A narrow red strip can be wholly inside a pixel without covering its center.
use super::*;
use tileink::scene3d::{Msaa, Renderer3D, View, pbr};

#[cfg(any(feature = "dx12", feature = "vulkan"))]
#[test]
fn posed_cutout_rechecks_transparency_on_atlas_or_cutoff_change() -> Result<()> {
    posed_cutout(RayGeometry::Tileink)
}

pub(super) fn posed_cutout(geometry: RayGeometry) -> Result<()> {
    check_posed_cutout(geometry, false)
}

#[cfg(any(feature = "dx12", feature = "vulkan"))]
#[test]
fn nonperiodic_omm_keeps_source_and_cluster_order_through_pose_changes() -> Result<()> {
    for geometry in [RayGeometry::Tileink, RayGeometry::RtxMegaGeometry] {
        check_posed_cutout(geometry, true)?;
    }
    Ok(())
}

fn check_posed_cutout(geometry: RayGeometry, irregular: bool) -> Result<()> {
    use tileink::scene3d::deform::Stream;
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let base = vertices().map(|mut v| {
        v.uv = [v.position[0] / 8. + 0.5, v.position[1] / 8. + 0.5];
        v
    });
    // Rotate both triangles of the final quad without changing UVs or
    // winding. Its faces cannot be decoded from their index modulo four.
    let copies: u32 = if irregular { 3 } else { 1 };
    let base: Vec<_> = (0..copies)
        .flat_map(|i| {
            base.map(|mut v| {
                v.position[0] += 10. * i as f32;
                v
            })
        })
        .collect();
    let indices = if irregular {
        &[0, 1, 2, 2, 3, 0, 4, 5, 6, 6, 7, 4, 9, 10, 8, 8, 10, 11][..]
    } else {
        QUAD
    };
    let mesh = if geometry == RayGeometry::RtxMegaGeometry {
        // CLAS order is different from triangle order, even across cards.
        Mesh::with_ray_clusters(
            &ctx,
            &base,
            indices,
            None,
            &[9, 2, 9, 1, 2, 1][..indices.len() / 3],
        )?
    } else {
        Mesh::new(&ctx, &base, indices)?
    };
    let (pose, upload) = Stream::from_vertices(&ctx, &base)?;
    upload.wait()?;
    let chain = LodChain::new(&mesh).with_stream(&pose, None)?;
    let upload_mask = |reverse: bool, low: u8| -> Result<pbr::Atlas> {
        let mut pixels = vec![255u8; 128 * 128 * 4];
        for (i, pixel) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            if (i % 128 < 64) != reverse {
                pixel[3] = low;
            }
        }
        let (atlas, upload) = pbr::Atlas::upload(&ctx, [([128, 128], pixels.as_slice())])?;
        upload.wait()?;
        Ok(atlas)
    };
    let left = upload_mask(false, 0)?;
    let right = upload_mask(true, 0)?;
    let partial = upload_mask(false, 127)?;
    let mut data: Vec<_> = (0..copies)
        .flat_map(|i| [-2., 2.].map(|x| [x + i as f32 * 10., 0., -1., 0.]))
        .collect();
    data.extend(vec![[0., 0., 1., 10.]; data.len()]);
    let rays = d.upload([copies * 2, 2], &data)?;
    let mut cache = QueryCache::new(&d);
    if geometry == RayGeometry::RtxMegaGeometry && !super::clusters::supported(&d, &mut cache) {
        return Ok(());
    }
    cache.set_ray_geometry(geometry)?;
    let mut q = GpuQueries::new(&d, [copies * 2, 1])?;
    let mut material = pbr::Material::default();
    material.maps[0] = Some(pbr::Map {
        image: 0,
        uv: 0,
        address: [tileink::scene3d::AddressMode::Repeat; 2],
        nearest: false,
        minification: pbr::Minification::Linear,
        offset: [0.; 2],
        scale: [1.; 2],
        rotation: 0.,
    });
    let mut old_z = 0.;
    for (atlas, cutoff, hits, z) in [
        (&left, 0.5, [false, true], 0.),
        (&left, 0.5, [false, true], 1.),
        (&right, 0.5, [true, false], 1.),
        (&right, 0., [true, true], 1.),
        (&partial, 0.5, [false, true], 1.),
        (&partial, 0.49, [true, true], 1.),
        (&partial, 0.5, [false, true], 1.),
        (&left, 0.5, [false, true], 1.),
    ] {
        if z != old_z {
            old_z = z;
            let mut moved = base.clone();
            for v in &mut moved {
                v.position[2] = z;
            }
            pose.update_vertices(&moved)?.wait()?;
        }
        material.cutoff = Some(cutoff);
        let scene = pbr::Scene {
            instances: &[pbr::Instance {
                geometry: &chain,
                material: 0,
                motion_id: 1,
                model: Mat4::IDENTITY,
            }],
            materials: std::slice::from_ref(&material),
            atlas,
            msaa: Msaa::Off,
            max_error_pixels: 0.,
            max_transparent_layers: 1,
        };
        let view = scene.queries(&mut cache, |_| QueryFlags::default())?;
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        if std::ptr::eq(atlas, &raw const left) && cutoff > 0. && d.supports_opacity_micromaps() {
            assert_eq!(view.opacity_mapped_triangles(), u64::from(copies * 2));
        }
        q.run(view, &rays, 255)?.wait()?;
        let out = d.read_f32(q.texture())?;
        for (p, expected) in out[..copies as usize * 2]
            .iter()
            .zip(hits.into_iter().cycle())
        {
            assert_eq!(p[0], f32::from(expected));
            if expected {
                assert_eq!(p[2], z + 1.);
            }
        }
    }
    if irregular {
        // A later opaque placement sharing the BLAS must disable the
        // entire slot's mask, even for rays missing the first placement.
        let scene = pbr::Scene {
            instances: &[
                pbr::Instance {
                    geometry: &chain,
                    material: 0,
                    motion_id: 1,
                    model: Mat4::from_translation(100. * Vec3::X),
                },
                pbr::Instance {
                    geometry: &chain,
                    material: 1,
                    motion_id: 2,
                    model: Mat4::IDENTITY,
                },
            ],
            materials: &[material, pbr::Material::default()],
            atlas: &left,
            msaa: Msaa::Off,
            max_error_pixels: 0.,
            max_transparent_layers: 1,
        };
        let view = scene.queries(&mut cache, |_| QueryFlags::default())?;
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        assert_eq!(view.opacity_mapped_triangles(), 0);
        q.run(view, &rays, 255)?.wait()?;
        assert!(d.read_f32(q.texture())?[..6].iter().all(|p| p[0] != 0.));
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn local_rebinds_when_glass_enters_and_leaves_the_palette() -> Result<()> {
    let Some((ctx, device)) = device()? else {
        return Ok(());
    };
    // Force both signs of the repeat seam, all four sRGB neighbors and
    // a footprint large enough to observe a switch back to mip filtering.
    let texels = [
        255, 0, 12, 255, 227, 255, 56, 255, 250, 10, 255, 255, 255, 93, 0, 255, 245, 123, 249, 255,
        224, 48, 169, 255,
    ];
    // The image period is three, even though the padded atlas pitch is 16.
    let (atlas, upload) = pbr::Atlas::upload(
        &ctx,
        [
            ([3, 2], &texels[..]),
            ([2, 2], &texels[..16]),
            ([1, 1], &texels[..4]),
        ],
    )?;
    upload.wait()?;
    let mut quad = vertices();
    for v in &mut quad {
        v.uv = [v.position[0] * 10.25, v.position[1] * 9.75];
    }
    let mesh = Mesh::new(&ctx, &quad, QUAD)?;
    let geometry = LodChain::new(&mesh);
    let size = [32, 24];
    let target = ctx.create_texture(size[0], size[1])?;
    let mut material = pbr::Material {
        metallic: 0.,
        roughness: 0.4,
        double_sided: true,
        ..Default::default()
    };
    material.maps[0] = Some(pbr::Map {
        image: 0,
        uv: 0,
        address: [tileink::scene3d::AddressMode::Repeat; 2],
        nearest: false,
        minification: pbr::Minification::Linear,
        offset: [0.; 2],
        scale: [1.; 2],
        rotation: 0.,
    });
    let draw = |renderer: &mut Renderer3D, m: &pbr::Material, schedule| -> Result<Vec<[f32; 4]>> {
        let scene = pbr::Scene {
            atlas: &atlas,
            instances: &[pbr::Instance {
                geometry: &geometry,
                material: 0,
                motion_id: 1,
                model: Mat4::IDENTITY,
            }],
            materials: std::slice::from_ref(m),
            msaa: Msaa::Off,
            max_error_pixels: 0.,
            max_transparent_layers: 1,
        };
        let settings = pbr::RaySettings {
            mode: TransportMode::Hybrid,
            direct_lighting: pbr::DirectLighting::Deferred,
            environment: [0.1, 0.2, 1.],
            samples: 1,
            bounces: 3,
            path_roulette: false,
            schedule,
            ..Default::default()
        };
        scene
            .render_rays(
                renderer,
                &target,
                size,
                View::default(),
                settings,
                &[Light::lux([0., 0., -1.], [4., 0., 0.])],
            )?
            .wait()?;
        assert_eq!(renderer.ray_schedule(), Some(schedule));
        Ok(device.read_f32(renderer.ray_output().unwrap())?)
    };
    // Same material slot, same atlas and geometry. No explicit history reset.
    let mut renderer = Renderer3D::new(&ctx);
    let opaque = draw(&mut renderer, &material, PathSchedule::Local)?;
    material.maps[0].as_mut().unwrap().minification = pbr::Minification::LinearMipLinear;
    let filtered = draw(&mut renderer, &material, PathSchedule::Local)?;
    assert_ne!(opaque, filtered);
    assert_eq!(
        filtered,
        draw(
            &mut Renderer3D::new(&ctx),
            &material,
            PathSchedule::Megakernel
        )?
    );
    material.maps[0].as_mut().unwrap().minification = pbr::Minification::Linear;
    assert_eq!(opaque, draw(&mut renderer, &material, PathSchedule::Local)?);
    material.transmission = 1.;
    let glass = draw(&mut renderer, &material, PathSchedule::Local)?;
    assert!(opaque.iter().zip(&glass).any(|(a, b)| a[0] > b[0] + 0.2));
    assert_eq!(
        glass,
        draw(&mut Renderer3D::new(&ctx), &material, PathSchedule::Local)?
    );
    material.transmission = 0.;
    assert_eq!(opaque, draw(&mut renderer, &material, PathSchedule::Local)?);
    // Thin transmission switches both the direct proposal and its
    // complementary sky MIS weight to a two-sided distribution. Compare
    // with the general path that reads the material table for each.
    material.diffuse_transmission = 0.6;
    let thin = draw(&mut renderer, &material, PathSchedule::Local)?;
    assert_ne!(thin, opaque);
    assert_eq!(
        thin,
        draw(
            &mut Renderer3D::new(&ctx),
            &material,
            PathSchedule::Megakernel
        )?
    );
    material.diffuse_transmission = 0.;
    assert_eq!(opaque, draw(&mut renderer, &material, PathSchedule::Local)?);
    ctx.check_validation()?;
    Ok(())
}

fn textured_cutout(ctx: &NativeContext) -> Result<(pbr::Atlas, pbr::Material, [Vertex; 4])> {
    // A 2x2 mask plus one padding texel gives the atlas a power-of-two
    // pitch. Vary green independently of alpha so a wrong base-color
    // corner is observable even when the coverage decision is unchanged.
    // Local shadows use packed taps, the reference uses the original UVs.
    let texels = [
        255, 83, 255, 0, 255, 12, 255, 255, 255, 242, 255, 35, 255, 135, 255, 213,
    ];
    let (atlas, upload) = pbr::Atlas::upload(ctx, [([2, 2], &texels[..]), ([1, 1], &texels[..4])])?;
    upload.wait()?;
    let mut surface = vertices();
    for v in &mut surface {
        v.uv = [0.5 + v.position[0] / 8., 0.5 + v.position[1] / 8.];
    }
    let mut material = pbr::Material {
        metallic: 0.,
        roughness: 0.75,
        cutoff: Some(0.5),
        double_sided: true,
        ..Default::default()
    };
    material.maps[0] = Some(pbr::Map {
        image: 0,
        uv: 0,
        address: [tileink::scene3d::AddressMode::Repeat; 2],
        nearest: false,
        minification: pbr::Minification::Linear,
        offset: [0.; 2],
        scale: [1.; 2],
        rotation: 0.,
    });
    Ok((atlas, material, surface))
}

#[test]
fn dirty_transforms_preserve_cutout_uv_corners() -> Result<()> {
    let Some((ctx, device)) = device()? else {
        return Ok(());
    };
    let (atlas, material, surface) = textured_cutout(&ctx)?;
    let mesh = Mesh::new(&ctx, &surface, QUAD)?;
    let chain = LodChain::new(&mesh);
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &[material],
        instances: &[pbr::Instance {
            geometry: &chain,
            model: Mat4::from_translation(Vec3::Z * 0.25),
            motion_id: 1,
            material: 0,
        }],
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    let mut cache = QueryCache::new(&device);
    let mut hits = GpuVisibility::new(&device, [37, 13])?;
    hits.enable_secondary_motion();
    hits.set_materials(&atlas, scene.materials)?;
    let mut path = GpuTransport::new(&hits)?;
    path.schedule = PathSchedule::Local;
    path.sampling = PathSampling::Stratified;
    path.split_signals = true;
    let lights = GpuLights::new(&device, &[Light::lux([0., 0., 1.], [3.; 3])])?;
    let cfg = TransportSettings {
        mode: TransportMode::Path,
        rays: ReferenceSettings {
            samples: 1,
            max_bounces: 2,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut draw = |view: &QueryView| -> Result<Vec<[f32; 4]>> {
        hits.run(view, PrimaryCamera::default())?.wait()?;
        path.render(view, &hits, &lights, cfg)?.wait()?;
        Ok(device.read_f32(path.signals(&hits).ok_or("missing lighting")?.radiance)?)
    };
    let expected = draw(scene.queries(&mut cache, |_| QueryFlags::default())?)?;
    assert!(expected.iter().any(|v| v[1] > 0.));
    // Even identical rows enter the duplicate check. The claim must not
    // overwrite the UV pattern used by the compact Local material fetch.
    let rows = device.upload(
        [1, 3],
        &[[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.25]],
    )?;
    let slots = device.upload([2, 1], &[[0.; 4]; 2])?;
    let actual = draw(cache.gpu_dirty_transforms(&rows, &slots)?)?;
    for (i, (a, b)) in actual.iter().zip(expected).enumerate() {
        assert_eq!(*a, b, "texel {i}");
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn local_cutout_shadow_preserves_disconnected_faces_in_the_same_mesh() -> Result<()> {
    let Some((ctx, device)) = device()? else {
        return Ok(());
    };
    let (atlas, material, surface) = textured_cutout(&ctx)?;
    // The upper sheet casts a shadow on the right of the lower one.
    // Its cutout runs perpendicular to the lower sheet's cutout.
    let blocker = surface.map(|v| Vertex {
        position: [3. + v.position[0] * 0.25, v.position[1], 1.],
        uv: [v.uv[1], v.uv[0]],
        ..v
    });
    let indices = [0, 1, 2, 2, 3, 0, 4, 5, 6, 6, 7, 4];
    let size = [64, 32];
    let target = ctx.create_texture(size[0], size[1])?;
    let mut renderer = Renderer3D::new(&ctx);
    let sun = Light::lux([-1., 0., -1.], [3.; 3]);
    let lamps = [sun, Light::lux([0., 0., -1.], [0., 0., 4.])];
    let render_surface = |output: &tileink::NativeTexture,
                          mesh: &Mesh,
                          renderer: &mut Renderer3D,
                          schedule,
                          emit: f32,
                          lights: &[Light],
                          back: f32,
                          bounces,
                          sampling,
                          source: &pbr::Material|
     -> Result<Vec<[f32; 4]>> {
        let mut material = source.clone();
        material.emissive = [0., emit, 0.];
        material.emissive_strength = 2.;
        material.diffuse_transmission = back;
        let geometry = LodChain::new(mesh);
        let scene = pbr::Scene {
            atlas: &atlas,
            instances: &[pbr::Instance {
                geometry: &geometry,
                material: 0,
                motion_id: 1,
                model: Mat4::IDENTITY,
            }],
            materials: std::slice::from_ref(&material),
            msaa: Msaa::Off,
            max_error_pixels: 0.,
            max_transparent_layers: 1,
        };
        let settings = pbr::RaySettings {
            mode: TransportMode::Hybrid,
            direct_lighting: pbr::DirectLighting::Deferred,
            environment: [0., 0., 0.1],
            samples: 1,
            bounces,
            sampling,
            path_roulette: false,
            schedule,
            ..Default::default()
        };
        let (w, h) = output.size();
        scene
            .render_rays(renderer, output, [w, h], View::default(), settings, lights)?
            .wait()?;
        // A supported Vulkan adapter can execute single-sun Local inline.
        // Extra lights and emissive geometry must retain the queue.
        match (schedule, renderer.ray_schedule()) {
            (PathSchedule::Local, Some(PathSchedule::Megakernel)) => {
                assert!(cfg!(feature = "vulkan") && lights.len() == 1 && emit == 0.);
            }
            (requested, actual) => assert_eq!(actual, Some(requested)),
        }
        Ok(device.read_f32(renderer.ray_output().unwrap())?)
    };
    let draw_path = |mesh: &Mesh,
                     renderer: &mut Renderer3D,
                     schedule,
                     emit,
                     count: usize,
                     bounces,
                     sampling| {
        render_surface(
            &target,
            mesh,
            renderer,
            schedule,
            emit,
            &lamps[..count],
            0.,
            bounces,
            sampling,
            &material,
        )
    };
    let draw = |mesh: &Mesh, renderer: &mut Renderer3D, schedule, emit, count| {
        draw_path(
            mesh,
            renderer,
            schedule,
            emit,
            count,
            3,
            PathSampling::Stratified,
        )
    };
    let mut verts = [surface, blocker].concat();
    let mesh = Mesh::new(&ctx, &verts, &indices)?;
    let mut reference = Renderer3D::new(&ctx);
    let expected = draw(&mesh, &mut reference, PathSchedule::Megakernel, 0., 1)?;
    let a = expected[10 * 64 + 46][0];
    let b = expected[21 * 64 + 46][0];
    assert!(a.max(b) > 0.1 && a.min(b) < 0.01, "shadow {a} {b}");
    assert!(expected.iter().any(|p| p[0] > p[1] + 0.1));
    assert_eq!(
        expected,
        draw(&mesh, &mut renderer, PathSchedule::Local, 0., 1)?
    );
    // Change just the dielectric tint in the same material slot. Both
    // Local passes must drop the white-tint specialization immediately.
    let mut tinted = material.clone();
    tinted.specular_color = [0.15, 0.7, 1.];
    let tint = |renderer: &mut Renderer3D, schedule| {
        render_surface(
            &target,
            &mesh,
            renderer,
            schedule,
            0.,
            &lamps[..1],
            0.,
            3,
            PathSampling::Stratified,
            &tinted,
        )
    };
    let colored = tint(&mut renderer, PathSchedule::Local)?;
    assert_ne!(colored, expected);
    assert_eq!(colored, tint(&mut reference, PathSchedule::Megakernel)?);
    // Restore both palettes so the next comparison has the same Sobol index.
    assert_eq!(
        expected,
        draw(&mesh, &mut reference, PathSchedule::Megakernel, 0., 1)?
    );
    assert_eq!(
        expected,
        draw(&mesh, &mut renderer, PathSchedule::Local, 0., 1)?
    );
    // With the sun behind the sheet, only diffuse transmission can
    // supply red. Rejecting every back-facing shadow ray loses it.
    let sheet = Mesh::new(&ctx, &surface, QUAD)?;
    let backlit = |schedule, back| {
        render_surface(
            &target,
            &sheet,
            &mut Renderer3D::new(&ctx),
            schedule,
            0.,
            &[Light::lux([0., 0., 1.], [3., 0., 0.])],
            back,
            3,
            PathSampling::Stratified,
            &material,
        )
    };
    let opaque = backlit(PathSchedule::Local, 0.)?;
    let thin = backlit(PathSchedule::Local, 0.6)?;
    assert!(thin.iter().zip(&opaque).any(|(a, b)| a[0] > b[0] + 0.1));
    assert_eq!(thin, backlit(PathSchedule::Megakernel, 0.6)?);
    assert_eq!(opaque, backlit(PathSchedule::Megakernel, 0.)?);

    // A masked all-zero UV pattern collides with the 24-bit opaque code.
    // At the repeat seam its bilinear alpha is 503/1020, just below 0.5.
    // This sheet must cast no shadow on the independently indexed receiver.
    let zero = Mesh::new(&ctx, &blocker.map(|v| Vertex { uv: [0.; 2], ..v }), QUAD)?;
    let floor = Mesh::new(&ctx, &surface, QUAD)?;
    let floor = LodChain::new(&floor);
    let zero = LodChain::new(&zero);
    let mut pair = [&floor, &zero].map(|geometry| pbr::Instance {
        geometry,
        material: 0,
        motion_id: 1,
        model: Mat4::IDENTITY,
    });
    pair[1].material = 1;
    pair[1].motion_id = 2;
    let seam = |schedule, cutoff| -> Result<Vec<[f32; 4]>> {
        let mut sheet = material.clone();
        sheet.cutoff = Some(cutoff);
        let scene = pbr::Scene {
            atlas: &atlas,
            instances: &pair,
            materials: &[
                pbr::Material {
                    metallic: 0.,
                    ..Default::default()
                },
                sheet,
            ],
            msaa: Msaa::Off,
            max_error_pixels: 0.,
            max_transparent_layers: 1,
        };
        let settings = pbr::RaySettings {
            mode: TransportMode::Hybrid,
            direct_lighting: pbr::DirectLighting::Deferred,
            environment: [0., 0., 0.1],
            samples: 1,
            bounces: 3,
            sampling: PathSampling::Stratified,
            path_roulette: false,
            schedule,
            ..Default::default()
        };
        let mut renderer = Renderer3D::new(&ctx);
        scene
            .render_rays(
                &mut renderer,
                &target,
                size,
                View::default(),
                settings,
                &lamps[..1],
            )?
            .wait()?;
        Ok(device.read_f32(renderer.ray_output().unwrap())?)
    };
    let clear = seam(PathSchedule::Megakernel, 0.5)?;
    let closed = seam(PathSchedule::Megakernel, 0.48)?;
    assert!(clear.iter().zip(&closed).any(|(a, b)| a[0] > b[0] + 0.1));
    assert_eq!(clear, seam(PathSchedule::Local, 0.5)?);
    assert_eq!(closed, seam(PathSchedule::Local, 0.48)?);

    // The same triangle soup with identity indices can derive the face ID
    // from the vertex ID. Permute vertices without changing triangle order
    // to force the indexed path again with exactly the same buffer lengths.
    let mut expanded = indices.map(|i| verts[i as usize]);
    let mut order = std::array::from_fn::<_, 12, _>(|i| i as u32);
    for sequential in [true, false] {
        if !sequential {
            expanded.swap(0, 9);
            order.swap(0, 9);
        }
        let other = Mesh::new(&ctx, &expanded, &order)?;
        let next = draw(&mesh, &mut reference, PathSchedule::Megakernel, 0., 1)?;
        let actual = draw(&other, &mut renderer, PathSchedule::Local, 0., 1)?;
        for (i, (a, b)) in next.iter().zip(&actual).enumerate() {
            assert_eq!(a, b, "sequential {sequential}, pixel {i}");
        }
    }
    // Only the leading corner holds the primitive number. The remaining
    // corners can even reference leading vertices of other triangles.
    let leading = [0, 2, 4, 6, 1, 3, 5, 7].map(|i| verts[i]);
    let shared = Mesh::new(&ctx, &leading, &[0, 4, 1, 1, 5, 0, 2, 6, 3, 3, 7, 2])?;
    let expected = draw(&mesh, &mut reference, PathSchedule::Megakernel, 0., 1)?;
    let actual = draw(&shared, &mut renderer, PathSchedule::Local, 0., 1)?;
    assert_eq!(expected, actual);
    // Switch to non-corner UVs without replacing the viewport. Both
    // schedules must use the same frame index and thus the same path draws.
    for uv in [[1., 0.5], [0.25, 1.]] {
        verts[7].uv = uv;
        let other = Mesh::new(&ctx, &verts, &indices)?;
        let next = draw(&other, &mut reference, PathSchedule::Megakernel, 0., 1)?;
        let actual = draw(&other, &mut renderer, PathSchedule::Local, 0., 1)?;
        for (i, (a, b)) in next.iter().zip(&actual).enumerate() {
            assert_eq!(a, b, "UV {uv:?}, pixel {i}");
        }
    }
    // Rebuild the one-bit mask specialization on both transitions.
    for count in [2, 1] {
        let next = draw(&mesh, &mut reference, PathSchedule::Megakernel, 0., count)?;
        let actual = draw(&mesh, &mut renderer, PathSchedule::Local, 0., count)?;
        if count == 2 {
            assert!(next[10 * 64 + 46][2] > expected[10 * 64 + 46][2] + 0.2);
        }
        for (i, (a, b)) in next.iter().zip(&actual).enumerate() {
            assert_eq!(a, b, "{count} lamps, pixel {i}");
        }
    }
    // Two overlapping cutouts allow a second bounce between the sheets.
    // The resumed hit needs its own geometric normal for the sky MIS weight.
    let tilted = surface.map(|v| Vertex {
        position: [v.position[0], v.position[1], 1. + v.position[0] * 0.125],
        normal: Vec3::new(-0.125, 0., 1.).normalize().to_array(),
        uv: [1. - v.uv[0], v.uv[1]],
    });
    let layers = Mesh::new(&ctx, &[surface, tilted].concat(), &indices)?;
    // Cross the nine-row band limit with partial tiles on both axes.
    // The full-frame queue must restore the same samples and pixel IDs.
    let tall = ctx.create_texture(83, 397)?;
    let draw_tall = |schedule, depth| {
        render_surface(
            &tall,
            &layers,
            &mut Renderer3D::new(&ctx),
            schedule,
            0.,
            &lamps[..1],
            0.,
            depth,
            PathSampling::Stratified,
            &material,
        )
    };
    let tall_result = draw_tall(PathSchedule::Local, 3)?;
    assert_eq!(tall_result, draw_tall(PathSchedule::Megakernel, 3)?);
    assert_ne!(tall_result, draw_tall(PathSchedule::Megakernel, 1)?);
    // For this near-pole normal, squaring the last component of the
    // tangent separately changes the length by one ULP. This can change
    // the next direction even though the visibility and material match.
    let near_pole = surface.map(|v| Vertex {
        normal: [0.000_907_189_45, -0.039_301_712, 0.999_226_9],
        ..v
    });
    let smooth = Mesh::new(&ctx, &near_pole, QUAD)?;
    let smooth_result = |schedule| draw(&smooth, &mut Renderer3D::new(&ctx), schedule, 0., 1);
    let expected_smooth = smooth_result(PathSchedule::Megakernel)?;
    let actual_smooth = smooth_result(PathSchedule::Local)?;
    for (i, (a, b)) in expected_smooth.iter().zip(&actual_smooth).enumerate() {
        assert_eq!(a, b, "near-pole cutout pixel {i}");
    }
    let render_layers = |schedule, depth| {
        draw_path(
            &layers,
            &mut Renderer3D::new(&ctx),
            schedule,
            0.,
            1,
            depth,
            PathSampling::Stratified,
        )
    };
    let full = render_layers(PathSchedule::Megakernel, 3)?;
    let short = render_layers(PathSchedule::Megakernel, 1)?;
    assert!(full.iter().zip(short).any(|(a, b)| a[2] > b[2] + 1e-5));
    let resumed = render_layers(PathSchedule::Local, 3)?;
    for (i, (a, b)) in full.iter().zip(resumed).enumerate() {
        assert_eq!(*a, b, "resumed cutout pixel {i}");
    }
    // Switching samplers at 1 SPP must change both halves of the path.
    // The independent draw uses PCG for non-camera domains.
    let mut local = Renderer3D::new(&ctx);
    let mut general = Renderer3D::new(&ctx);
    // Repeated frames must advance the Sobol point even with the same seed.
    for (frame, sampling) in [
        PathSampling::Stratified,
        PathSampling::Stratified,
        PathSampling::Independent,
        PathSampling::Stratified,
    ]
    .into_iter()
    .enumerate()
    {
        let expected = draw_path(
            &layers,
            &mut general,
            PathSchedule::Megakernel,
            0.,
            1,
            3,
            sampling,
        )?;
        let actual = draw_path(&layers, &mut local, PathSchedule::Local, 0., 1, 3, sampling)?;
        if frame == 1 || sampling == PathSampling::Independent {
            assert_ne!(expected, full);
        }
        for (i, (a, b)) in expected.iter().zip(actual).enumerate() {
            assert_eq!(*a, b, "{sampling:?} cutout pixel {i}");
        }
    }
    // A palette edit adds an emitting mesh. Its radiance can still be
    // visible after the last scatter, so a terminal occlusion test is invalid.
    let lit = draw(&mesh, &mut reference, PathSchedule::Megakernel, 1., 1)?;
    assert!(lit.iter().any(|v| v[1] >= 2.));
    let actual = draw(&mesh, &mut renderer, PathSchedule::Local, 1., 1)?;
    for (i, (a, b)) in lit.iter().zip(&actual).enumerate() {
        assert_eq!(a, b, "emissive pixel {i}");
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn hybrid_cutouts_match_closest_hits_and_rebind_coverage() -> Result<()> {
    let Some((ctx, device)) = device()? else {
        return Ok(());
    };
    // The first texel is transparent. Use opposite UV0 and UV3 values on
    // the extended mesh so a lost vertex input cannot pass this test.
    let texels = [255, 255, 255, 0, 255, 255, 255, 255];
    let (atlas, upload) = pbr::Atlas::upload(&ctx, [([2, 1], &texels[..])])?;
    upload.wait()?;
    let size = [32, 16];
    let target = ctx.create_texture(size[0], size[1])?;
    for extended in [false, true] {
        let mut quad = vertices();
        let mut extra = [pbr::Attributes::default(); 4];
        for (v, attr) in quad.iter_mut().zip(&mut extra) {
            let u = 0.5 + v.position[0] / 8.;
            attr.extra_uv[2] = [u, 0.5];
            attr.color[3] = 0.5;
            v.uv = [if extended { 1. - u } else { u }, 0.5];
        }
        let mesh = if extended {
            Mesh::with_attributes(&ctx, &quad, QUAD, &extra)?
        } else {
            Mesh::new(&ctx, &quad, QUAD)?
        };
        let chain = LodChain::new(&mesh);
        let mut renderer = Renderer3D::new(&ctx);
        let mut reference = Renderer3D::new(&ctx);
        let instances = [0, 1].map(|i| pbr::Instance {
            geometry: &chain,
            motion_id: i as u64 + 1,
            material: i,
            model: Mat4::from_translation(Vec3::Z * if i == 0 { 0.25 } else { 0. }),
        });
        let value = if extended { 0.5 } else { 1. };
        for (shift, nearest, blend, factor, expected) in [
            (0., true, false, 1., [false, true]),
            (0.5, true, false, 1., [true, false]),
            (0., false, false, 1., [false, true]),
            (0., true, true, 0.4, [false, false]),
            (0., true, true, 1., [false, true]),
        ] {
            let mut front = pbr::Material {
                color: [0., 0., 0., factor],
                emissive: [1., 0., 0.],
                emissive_strength: 1.,
                cutoff: (!blend).then_some(0.5 * value),
                blend,
                ..Default::default()
            };
            front.maps[0] = Some(pbr::Map {
                image: 0,
                uv: if extended { 3 } else { 0 },
                address: [tileink::scene3d::AddressMode::Repeat; 2],
                nearest,
                minification: pbr::Minification::default(),
                offset: [shift, 0.],
                scale: [1., 1.],
                rotation: 0.,
            });
            let back = pbr::Material {
                color: [0., 0., 0., 1.],
                emissive: [0., 1., 0.],
                emissive_strength: 1.,
                ..Default::default()
            };
            let scene = pbr::Scene {
                atlas: &atlas,
                instances: &instances,
                materials: &[front, back],
                msaa: Msaa::Off,
                max_error_pixels: 0.,
                max_transparent_layers: 1,
            };
            let settings = pbr::RaySettings {
                mode: TransportMode::Hybrid,
                bounces: 0,
                environment: [0.; 3],
                direct_lighting: pbr::DirectLighting::Deferred,
                ..Default::default()
            };
            let frame =
                scene.render_rays(&mut renderer, &target, size, View::default(), settings, &[])?;
            let raster = frame
                .submissions
                .iter()
                .any(|j| j.pass_info().unwrap().0 == "Raster visibility");
            if cfg!(feature = "dx12") {
                assert!(raster);
            }
            assert_eq!(
                raster,
                frame
                    .submissions
                    .iter()
                    .any(|j| j.pass_info().unwrap().0 == "Hybrid lighting")
            );
            frame.wait()?;
            let pixels = device.read_f32(renderer.ray_output().unwrap())?;
            scene
                .render_rays(
                    &mut reference,
                    &target,
                    size,
                    View::default(),
                    pbr::RaySettings {
                        mode: TransportMode::Path,
                        direct_lighting: pbr::DirectLighting::Integrated,
                        ..settings
                    },
                    &[],
                )?
                .wait()?;
            let traced = device.read_f32(reference.ray_output().unwrap())?;
            for (x, visible) in [8, 23].into_iter().zip(expected) {
                let hit = pixels[8 * 32 + x];
                // A registered emitter uses continuous coverage for its energy
                // even though the closest-hit test itself is binary.
                let red = if blend { value * factor } else { 1. };
                let color = if visible {
                    [red, 0., 0., 1.]
                } else {
                    [0., 1., 0., 1.]
                };
                for actual in [hit, traced[8 * 32 + x]] {
                    assert!(
                        actual.iter().zip(color).all(|(a, b)| (a - b).abs() < 1e-5),
                        "extended={extended} blend={blend} nearest={nearest} shift={shift} factor={factor} x={x} expected {color:?}, got {actual:?}"
                    );
                }
            }
        }
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn hybrid_resolves_subpixel_visibility_before_lighting() -> Result<()> {
    check_subpixel_visibility(TransportMode::Hybrid)
}

#[test]
fn path_rr_resolves_subpixel_visibility_before_lighting() -> Result<()> {
    if std::env::var_os("TILEINK_DLSS_RR").is_none() {
        return Ok(());
    }
    check_subpixel_visibility(TransportMode::Path)
}

fn check_subpixel_visibility(mode: TransportMode) -> Result<()> {
    let Some((ctx, device)) = device()? else {
        return Ok(());
    };
    let (atlas, upload) = pbr::Atlas::upload(&ctx, [])?;
    upload.wait()?;
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let view = View::default();
    let material = pbr::Material {
        color: [1., 0., 0., 1.],
        metallic: 0.,
        specular: 0.,
        ..Default::default()
    };
    let sun = Light::lux([0., 0., -1.], [std::f32::consts::PI, 0., 0.]);
    // Isolate coverage from light selection. Integrated samples one source,
    // while Deferred can evaluate the directional lamp exactly.
    let emitter = pbr::Material {
        color: [0., 0., 0., 1.],
        emissive: [1., 0., 0.],
        emissive_strength: 1.,
        metallic: 0.,
        specular: 0.,
        ..Default::default()
    };
    let mut renderer = Renderer3D::new(&ctx);
    let mut draw = |samples,
                    offset: f32,
                    schedule,
                    direct_lighting,
                    filter: Option<RayFilter>|
     -> Result<Vec<[f32; 4]>> {
        let size = if filter.is_some() {
            [321, 181]
        } else {
            [17, 13]
        };
        let target = ctx.create_texture(size[0], size[1])?;
        let pixel = 6. * (view.vertical_fov * 0.5).tan() / size[1] as f32;
        let integrated = direct_lighting == pbr::DirectLighting::Integrated;
        let scene = pbr::Scene {
            atlas: &atlas,
            materials: std::slice::from_ref(if integrated { &emitter } else { &material }),
            instances: &[pbr::Instance {
                motion_id: 1,
                model: Mat4::from_translation(Vec3::X * (offset * pixel))
                    * Mat4::from_scale(Vec3::new(0.4 * pixel / 8., 1., 1.)),
                material: 0,
                geometry: &chain,
            }],
            msaa: Msaa::Off,
            max_error_pixels: 0.,
            max_transparent_layers: 1,
        };
        scene
            .render_rays(
                &mut renderer,
                &target,
                size,
                view,
                pbr::RaySettings {
                    samples,
                    bounces: 0,
                    mode,
                    direct_lighting,
                    filter,
                    single_frame: filter.is_some()
                        && !matches!(filter, Some(RayFilter::RayReconstruction(RayModel::F))),
                    schedule,
                    environment: [0., 1., 0.],
                    ..Default::default()
                },
                if integrated {
                    &[]
                } else {
                    std::slice::from_ref(&sun)
                },
            )?
            .wait()?;
        Ok(device.read_f32(renderer.ray_output().ok_or("missing radiance")?)?)
    };
    use PathSchedule::{Local, Megakernel};
    use pbr::DirectLighting::{Deferred, Integrated};
    if mode == TransportMode::Path {
        // The strip is narrower than a pixel. The center ray either misses
        // it completely or sees only red, even with many lighting samples.
        for (model, schedule) in [(RayModel::F, Local), (RayModel::Default, Megakernel)] {
            for offset in [0., 0.25] {
                let filter = RayFilter::RayReconstruction(model);
                let pixels = draw(64, offset, schedule, Integrated, Some(filter))?;
                let c = pixels[90 * 321 + 160];
                assert!(
                    (c[0] - 0.4).abs() < 0.06 && (c[1] - 0.6).abs() < 0.06,
                    "lost Path coverage during {model:?} composition: {offset} {c:?}"
                );
            }
        }
        ctx.check_validation()?;
        return Ok(());
    }
    assert_eq!(draw(1, 0.25, Local, Deferred, None)?[110], [0., 1., 0., 1.]);
    for direct in [Deferred, Integrated] {
        for schedule in [Megakernel, Local] {
            for offset in [0.25, -0.25] {
                let pixels = draw(4, offset, schedule, direct, None)?;
                let c = pixels[110];
                assert!(
                    (c[0] - 0.5).abs() < 0.001 && (c[1] - 0.5).abs() < 0.001,
                    "lost coverage or misweighted direct light: {direct:?} {schedule:?} {c:?}"
                );
                assert_eq!(c[3], 1.);
                assert_eq!(pixels[109], [0., 1., 0., 1.]);
            }
        }
    }
    for offset in [-0.25, 0., 0.25] {
        let pixels = draw(64, offset, Local, Integrated, None)?;
        for y in 0..13 {
            let c = pixels[y * 17 + 8];
            assert!(
                (c[0] - 0.4).abs() < 0.06 && (c[1] - 0.6).abs() < 0.06,
                "{offset} {c:?}"
            );
        }
    }
    // The first hit can be a miss or the thin emitter. Neither guide
    // describes both surfaces. Check the final SDK composition as well.
    for (sdk, method) in [
        ("TILEINK_NRD", RayFilter::Reblur),
        ("TILEINK_NRD", RayFilter::Relax),
        (
            "TILEINK_DLSS_RR",
            RayFilter::RayReconstruction(RayModel::Default),
        ),
        // A continuous frame must also integrate every primary sample.
        ("TILEINK_DLSS_RR", RayFilter::RayReconstruction(RayModel::F)),
    ] {
        if std::env::var_os(sdk).is_none() {
            continue;
        }
        for offset in [0., 0.25] {
            let pixels = draw(64, offset, Local, Integrated, Some(method))?;
            let c = pixels[90 * 321 + 160];
            assert!(
                (c[0] - 0.4).abs() < 0.06 && (c[1] - 0.6).abs() < 0.06,
                "mixed surface lost during {method:?} composition: {offset} {c:?}"
            );
        }
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn masked_reconstruction_reuses_raster_guides_after_an_opaque_frame() -> Result<()> {
    let Some((ctx, _)) = device()? else {
        return Ok(());
    };
    let (atlas, upload) = pbr::Atlas::upload(&ctx, [])?;
    upload.wait()?;
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let mut renderer = Renderer3D::new(&ctx);
    let size = [321, 181];
    let target = ctx.create_texture(size[0], size[1])?;
    for (sdk, filter) in [
        (
            "TILEINK_DLSS_RR",
            RayFilter::RayReconstruction(RayModel::Default),
        ),
        ("TILEINK_NRD", RayFilter::Reblur),
        ("TILEINK_NRD", RayFilter::Relax),
    ] {
        if std::env::var_os(sdk).is_none() {
            continue;
        }
        for cutoff in [None, Some(0.5), None] {
            let scene = pbr::Scene {
                atlas: &atlas,
                materials: &[pbr::Material {
                    cutoff,
                    ..Default::default()
                }],
                instances: &[pbr::Instance {
                    geometry: &chain,
                    model: Mat4::IDENTITY,
                    motion_id: 1,
                    material: 0,
                }],
                msaa: Msaa::Off,
                max_error_pixels: 0.,
                max_transparent_layers: 1,
            };
            let frame = scene.render_rays(
                &mut renderer,
                &target,
                size,
                View::default(),
                pbr::RaySettings {
                    mode: TransportMode::Hybrid,
                    direct_lighting: pbr::DirectLighting::Deferred,
                    filter: Some(filter),
                    schedule: PathSchedule::Local,
                    single_frame: true,
                    ..Default::default()
                },
                &[],
            )?;
            let has = |name| {
                frame
                    .submissions
                    .iter()
                    .any(|j| j.pass_info().unwrap().0 == name)
            };
            if cfg!(feature = "dx12") || has("Raster visibility") {
                assert!(!has("Primary visibility"));
                assert!(has("Raster visibility") && has("G-buffer resolve"));
                assert!(has("Hybrid lighting"));
                assert_eq!(
                    renderer.ray_plan().unwrap().direct,
                    pbr::DirectLighting::Deferred
                );
            }
            assert!(has("Ray filter"));
            frame.wait()?;
        }
    }
    ctx.check_validation()?;
    Ok(())
}

#[cfg(any(feature = "dx12", feature = "vulkan"))]
#[test]
fn local_filter_rebinds_raster_ids_and_atlas_across_lighting_changes() -> Result<()> {
    check_local_filter_sources(TransportMode::Hybrid)
}

#[test]
fn local_path_filter_rebinds_camera_and_atlas_across_lighting_changes() -> Result<()> {
    check_local_filter_sources(TransportMode::Path)
}

#[test]
fn restir_pt_keeps_resolved_sheet_sun_out_of_the_reservoir() -> Result<()> {
    if std::env::var_os("TILEINK_DLSS_RR").is_none() {
        return Ok(());
    }
    let Some((ctx, device)) = device()? else {
        return Ok(());
    };
    // Keep the actual cutout UV corners. An irregular mapping would
    // select the general material path without a separate sunlight guide.
    let (atlas, mut sheet, vertices) = textured_cutout(&ctx)?;
    sheet.diffuse_transmission = 0.5;
    let mesh = Mesh::new(&ctx, &vertices, QUAD)?;
    let chain = LodChain::new(&mesh);
    let scene = pbr::Scene {
        atlas: &atlas,
        instances: &[pbr::Instance {
            geometry: &chain,
            model: Mat4::IDENTITY,
            motion_id: 1,
            material: 0,
        }],
        materials: &[sheet],
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    let mut rgb = [[0., 0., 0.2]; 32];
    rgb[0] = [0., 0., 64.];
    let sky = GpuEnvironment::from_latlong(&device, [1, 32], &rgb)?
        .rotated(glam::Quat::from_rotation_x(std::f32::consts::FRAC_PI_2).to_array())?;
    let size = [96, 96];
    let target = ctx.create_texture(size[0], size[1])?;
    let mut baseline = None;
    for restir_pt in [None, Some(RestirPtEnhanced::default())] {
        let mut renderer = Renderer3D::new(&ctx);
        renderer.set_ray_environment(Some(sky.clone()))?;
        for frame in 0..2 {
            let submission = scene.render_rays(
                &mut renderer,
                &target,
                size,
                View::default(),
                pbr::RaySettings {
                    mode: TransportMode::Path,
                    schedule: PathSchedule::Local,
                    restir_pt,
                    filter: Some(RayFilter::RayReconstruction(RayModel::F)),
                    ..Default::default()
                },
                &[Light::lux([0., 0., -1.], [4., 0., 0.])],
            )?;
            let inline = submission
                .submissions
                .iter()
                .all(|job| job.pass_info().is_none_or(|p| p.0 != "Primary visibility"));
            // Vulkan implementations without a compatible inline path
            // never select the separate sheet guide.
            if !inline && cfg!(feature = "vulkan") {
                submission.wait()?;
                ctx.check_validation()?;
                return Ok(());
            }
            assert!(inline);
            submission.wait()?;
            assert_eq!(renderer.restir_history_index(), restir_pt.map(|_| frame));
        }
        // Check energy before reconstruction. RR treats differences in
        // variance as a change in the signal, particularly under a bright HDRI.
        let image = device.read_f32(renderer.ray_transport_output().ok_or("missing transport")?)?;
        let filtered = device.read_f32(renderer.ray_output().ok_or("missing RR output")?)?;
        let red = image.iter().map(|p| p[0]).sum::<f32>() / image.len() as f32;
        let blue = image.iter().map(|p| p[2]).sum::<f32>() / image.len() as f32;
        let composed = filtered.iter().map(|p| p[0]).sum::<f32>() / filtered.len() as f32;
        // Only the deterministic sun emits red. It is removed before
        // filtering, then added back once at the original sample.
        assert!(
            (red - composed).abs() < 0.01 * red,
            "composed sunlight {red} -> {composed}"
        );
        assert!(
            red > 0.1 && blue > 0.01,
            "sheet lost its sun or sky {red} {blue}"
        );
        if let Some((r, b)) = baseline {
            assert!(
                f32::abs(red - r) < 0.0001 * r,
                "deterministic sun {r} -> {red}"
            );
            assert!(f32::abs(blue - b) < 0.06 * b, "sky energy {b} -> {blue}");
        }
        baseline = Some((red, blue));
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn local_path_filter_keeps_opaque_light_samples_when_a_sheet_changes() -> Result<()> {
    if std::env::var_os("TILEINK_DLSS_RR").is_none() {
        return Ok(());
    }
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let (atlas, mut sheet, surface) = textured_cutout(&ctx)?;
    let mesh = Mesh::new(&ctx, &surface, QUAD)?;
    let geometry = LodChain::new(&mesh);
    // A disjoint coplanar sheet can change the set of active BSDFs, but
    // cannot shadow the receiver or be reached by any of its continuations.
    let instances = [0., 16.].map(|x| pbr::Instance {
        geometry: &geometry,
        model: Mat4::from_translation(Vec3::X * x),
        motion_id: if x == 0. { 1 } else { 2 },
        material: usize::from(x != 0.),
    });
    let mut rgb = [[0., 0., 0.2]; 32];
    rgb[0] = [0., 0., 64.];
    let sky = GpuEnvironment::from_latlong(&d, [1, 32], &rgb)?
        .rotated(glam::Quat::from_rotation_x(std::f32::consts::FRAC_PI_2).to_array())?;
    let size = [96, 96];
    let target = ctx.create_texture(size[0], size[1])?;
    let mut reference = None;
    for transmission in [0., 0.5] {
        sheet.diffuse_transmission = transmission;
        let scene = pbr::Scene {
            atlas: &atlas,
            instances: &instances,
            materials: &[
                pbr::Material {
                    metallic: 0.,
                    roughness: 0.75,
                    ..Default::default()
                },
                sheet.clone(),
            ],
            msaa: Msaa::Off,
            max_error_pixels: 0.,
            max_transparent_layers: 1,
        };
        let mut renderer = Renderer3D::new(&ctx);
        renderer.set_ray_environment(Some(sky.clone()))?;
        let frame = scene.render_rays(
            &mut renderer,
            &target,
            size,
            View::default(),
            pbr::RaySettings {
                mode: TransportMode::Path,
                filter: Some(RayFilter::RayReconstruction(RayModel::F)),
                schedule: PathSchedule::Local,
                ..Default::default()
            },
            &[Light::lux([0., 0., -1.], [4., 0., 0.])],
        )?;
        frame.wait()?;
        let pixels = d.read_f32(renderer.ray_output().ok_or("missing Path output")?)?;
        assert!(pixels.iter().any(|p| p[0] > 0.2 && p[2] > 0.));
        if let Some(previous) = &reference {
            for (i, (a, b)) in pixels.iter().zip(previous).enumerate() {
                assert_eq!(a, b, "opaque receiver at texel {i}");
            }
        } else {
            reference = Some(pixels);
        }
    }
    ctx.check_validation()?;
    Ok(())
}

fn check_local_filter_sources(mode: TransportMode) -> Result<()> {
    let Some((ctx, device)) = device()? else {
        return Ok(());
    };
    let (atlas, material, surface) = textured_cutout(&ctx)?;
    let mesh = Mesh::new(&ctx, &surface, QUAD)?;
    let chain = LodChain::new(&mesh);
    // Go past a full nine-row band and end on a partial 40x40 tile.
    let size = [321, 373];
    let target = ctx.create_texture(size[0], size[1])?;
    let lamps = [
        Light::lux([-1., 0., -1.], [3.; 3]),
        Light::lux([0., 0., -1.], [0., 0., 4.]),
    ];
    for (sdk, filter) in [
        ("TILEINK_NRD", RayFilter::Reblur),
        ("TILEINK_NRD", RayFilter::Relax),
        ("TILEINK_DLSS_RR", RayFilter::RayReconstruction(RayModel::F)),
    ] {
        if std::env::var_os(sdk).is_none() {
            continue;
        }
        let mut renderer = Renderer3D::new(&ctx);
        assert_eq!(renderer.ray_entry(), None);
        // Lighting changes switch the same viewport between compact and
        // public guides. Each second frame must use the previous object pose.
        for (count, entry) in [
            (1, PathEntry::Compute),
            (2, PathEntry::RayGeneration),
            (1, PathEntry::Compute),
        ] {
            let previous = renderer.ray_entry();
            renderer.set_path_entry(entry);
            // The setting affects the next render, not the published image.
            assert_eq!(renderer.ray_entry(), previous);
            for pose in 0..2 {
                let scene = pbr::Scene {
                    atlas: &atlas,
                    materials: std::slice::from_ref(&material),
                    instances: &[pbr::Instance {
                        geometry: &chain,
                        model: Mat4::from_translation(Vec3::X * (pose as f32 * 0.25)),
                        motion_id: 1,
                        material: 0,
                    }],
                    msaa: Msaa::Off,
                    max_error_pixels: 0.,
                    max_transparent_layers: 1,
                };
                let frame = scene.render_rays(
                    &mut renderer,
                    &target,
                    size,
                    View::default(),
                    pbr::RaySettings {
                        mode,
                        direct_lighting: pbr::DirectLighting::Deferred,
                        filter: Some(filter),
                        schedule: PathSchedule::Local,
                        ..Default::default()
                    },
                    &lamps[..count],
                )?;
                let has = |name| {
                    frame
                        .submissions
                        .iter()
                        .any(|j| j.pass_info().is_some_and(|pass| pass.0 == name))
                };
                let inline = count == 1
                    && (cfg!(feature = "dx12")
                        || renderer.ray_schedule() == Some(PathSchedule::Megakernel));
                if mode == TransportMode::Path {
                    assert!(has("Ray transport"));
                    assert!(!has("Raster visibility") && !has("G-buffer resolve"));
                    assert!(!has("Hybrid lighting"));
                    assert_eq!(
                        has("Primary visibility"),
                        !inline,
                        "{filter:?} {count} {pose}"
                    );
                } else if has("Raster visibility") {
                    assert_eq!(
                        has("G-buffer resolve"),
                        !inline,
                        "{filter:?} {count} {pose}"
                    );
                } else {
                    assert!(has("Primary visibility"));
                }
                assert!(has("Ray filter"));
                frame.wait()?;
                assert_eq!(renderer.ray_history_index(), Some(pose));
                // A two-sun Path pass may still support the requested entry.
                // A resumed queue and an explicit Compute choice must not use it.
                if entry == PathEntry::Compute
                    || renderer.ray_schedule() == Some(PathSchedule::Local)
                {
                    assert_eq!(renderer.ray_entry(), Some(PathEntry::Compute));
                } else {
                    assert!(renderer.ray_entry().is_some());
                }
                let pixels = device.read_f32(
                    renderer
                        .ray_output()
                        .ok_or("missing published Local color")?,
                )?;
                assert!(pixels.iter().flatten().all(|v| v.is_finite()));
                assert!(pixels.iter().any(|p| p[0] > 0.2));
            }
        }
    }
    ctx.check_validation()?;
    Ok(())
}
