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
    let draw = |renderer: &mut Renderer3D, m: &pbr::Material| -> Result<Vec<[f32; 4]>> {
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
            mode: TransportMode::Path,

            environment: [0.1, 0.2, 1.],
            samples: 1,
            bounces: 3,
            path_roulette: false,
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
        Ok(device.read_f32(renderer.ray_output().unwrap())?)
    };
    // Same material slot, same atlas and geometry. No explicit history reset.
    let mut renderer = Renderer3D::new(&ctx);
    let opaque = draw(&mut renderer, &material)?;
    material.maps[0].as_mut().unwrap().minification = pbr::Minification::LinearMipLinear;
    let filtered = draw(&mut renderer, &material)?;
    assert_ne!(opaque, filtered);
    assert_eq!(filtered, draw(&mut Renderer3D::new(&ctx), &material,)?);
    material.maps[0].as_mut().unwrap().minification = pbr::Minification::Linear;
    assert_eq!(opaque, draw(&mut renderer, &material)?);
    material.transmission = 1.;
    let glass = draw(&mut renderer, &material)?;
    assert!(opaque.iter().zip(&glass).any(|(a, b)| a[0] > b[0] + 0.2));
    assert_eq!(glass, draw(&mut Renderer3D::new(&ctx), &material)?);
    material.transmission = 0.;
    assert_eq!(opaque, draw(&mut renderer, &material)?);
    // Thin transmission switches both the direct proposal and its
    // complementary sky MIS weight to a two-sided distribution.
    material.diffuse_transmission = 0.6;
    let thin = draw(&mut renderer, &material)?;
    assert_ne!(thin, opaque);
    assert_eq!(thin, draw(&mut Renderer3D::new(&ctx), &material,)?);
    material.diffuse_transmission = 0.;
    assert_eq!(opaque, draw(&mut renderer, &material)?);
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
            mode: TransportMode::Path,

            environment: [0., 0., 0.1],
            samples: 1,
            bounces,
            sampling,
            path_roulette: false,
            ..Default::default()
        };
        let (w, h) = output.size();
        scene
            .render_rays(renderer, output, [w, h], View::default(), settings, lights)?
            .wait()?;
        Ok(device.read_f32(renderer.ray_output().unwrap())?)
    };
    let draw_path =
        |mesh: &Mesh, renderer: &mut Renderer3D, emit, count: usize, bounces, sampling| {
            render_surface(
                &target,
                mesh,
                renderer,
                emit,
                &lamps[..count],
                0.,
                bounces,
                sampling,
                &material,
            )
        };
    let draw = |mesh: &Mesh, renderer: &mut Renderer3D, emit, count| {
        draw_path(mesh, renderer, emit, count, 3, PathSampling::Stratified)
    };
    let mut verts = [surface, blocker].concat();
    let mesh = Mesh::new(&ctx, &verts, &indices)?;
    let expected = draw(&mesh, &mut renderer, 0., 1)?;
    let a = expected[10 * 64 + 46][0];
    let b = expected[21 * 64 + 46][0];
    assert!(a.max(b) > 0.1 && a.min(b) < 0.01, "shadow {a} {b}");
    assert!(expected.iter().any(|p| p[0] > p[1] + 0.1));
    // Change just the dielectric tint in the same material slot. Both
    // Local passes must drop the white-tint specialization immediately.
    let mut tinted = material.clone();
    tinted.specular_color = [0.15, 0.7, 1.];
    let tint = |renderer: &mut Renderer3D| {
        render_surface(
            &target,
            &mesh,
            renderer,
            0.,
            &lamps[..1],
            0.,
            3,
            PathSampling::Stratified,
            &tinted,
        )
    };
    let colored = tint(&mut renderer)?;
    assert_ne!(colored, expected);
    assert_eq!(colored, tint(&mut Renderer3D::new(&ctx))?);
    assert_eq!(expected, draw(&mesh, &mut renderer, 0., 1)?);
    // With the sun behind the sheet, only diffuse transmission can
    // supply red. Rejecting every back-facing shadow ray loses it.
    let sheet = Mesh::new(&ctx, &surface, QUAD)?;
    let backlit = |back| {
        render_surface(
            &target,
            &sheet,
            &mut Renderer3D::new(&ctx),
            0.,
            &[Light::lux([0., 0., 1.], [3., 0., 0.])],
            back,
            3,
            PathSampling::Stratified,
            &material,
        )
    };
    let opaque = backlit(0.)?;
    let thin = backlit(0.6)?;
    assert!(thin.iter().zip(&opaque).any(|(a, b)| a[0] > b[0] + 0.1));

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
    let seam = |cutoff| -> Result<Vec<[f32; 4]>> {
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
            mode: TransportMode::Path,

            environment: [0., 0., 0.1],
            samples: 1,
            bounces: 3,
            sampling: PathSampling::Stratified,
            path_roulette: false,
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
    let clear = seam(0.5)?;
    let closed = seam(0.48)?;
    assert!(clear.iter().zip(&closed).any(|(a, b)| a[0] > b[0] + 0.1));

    // The same triangle soup with identity indices can derive the face ID
    // from the vertex ID. Permute vertices without changing triangle order
    // to force the indexed path again with exactly the same buffer lengths.
    // Start both layouts with the same camera sample. Rebinding a mesh
    // resets light feedback but need not reset the viewport sample index.
    let mut reference = Renderer3D::new(&ctx);
    let mut renderer = Renderer3D::new(&ctx);
    let mut expanded = indices.map(|i| verts[i as usize]);
    let mut order = std::array::from_fn::<_, 12, _>(|i| i as u32);
    for sequential in [true, false] {
        if !sequential {
            expanded.swap(0, 9);
            order.swap(0, 9);
        }
        // Replacing a mesh invalidates NEE-AT correspondence, even when
        // the positions match. Replace both layouts and compare the cold
        // frame as well as two frames that actually consume light feedback.
        let indexed = Mesh::new(&ctx, &verts, &indices)?;
        let other = Mesh::new(&ctx, &expanded, &order)?;
        for frame in 0..3 {
            let next = draw(&indexed, &mut reference, 0., 1)?;
            let actual = draw(&other, &mut renderer, 0., 1)?;
            assert_eq!(reference.nee_at_history_index(), Some(frame));
            assert_eq!(renderer.nee_at_history_index(), Some(frame));
            for (i, (a, b)) in next.iter().zip(&actual).enumerate() {
                assert_eq!(a, b, "sequential {sequential}, frame {frame}, pixel {i}");
            }
        }
    }
    // Only the leading corner holds the primitive number. The remaining
    // corners can even reference leading vertices of other triangles.
    let leading = [0, 2, 4, 6, 1, 3, 5, 7].map(|i| verts[i]);
    let shared = Mesh::new(&ctx, &leading, &[0, 4, 1, 1, 5, 0, 2, 6, 3, 3, 7, 2])?;
    let expected = draw(&mesh, &mut reference, 0., 1)?;
    let actual = draw(&shared, &mut renderer, 0., 1)?;
    assert_eq!(expected, actual);
    // Switch to non-corner UVs without replacing the viewport. Both
    // layouts must use the same frame index and thus the same path draws.
    for uv in [[1., 0.5], [0.25, 1.]] {
        verts[7].uv = uv;
        let other = Mesh::new(&ctx, &verts, &indices)?;
        let expanded = indices.map(|i| verts[i as usize]);
        let plain = Mesh::new(
            &ctx,
            &expanded,
            &std::array::from_fn::<_, 12, _>(|i| i as u32),
        )?;
        let next = draw(&plain, &mut reference, 0., 1)?;
        let actual = draw(&other, &mut renderer, 0., 1)?;
        for (i, (a, b)) in next.iter().zip(&actual).enumerate() {
            assert_eq!(a, b, "UV {uv:?}, pixel {i}");
        }
    }
    // Rebuild the one-bit mask specialization on both transitions.
    // NEE-AT can select the sky or the original sun even with two lamps.
    // Compare equal-length sequences at the same receiver for both setups.
    let mut blue = [0.; 2];
    for count in [2, 1] {
        for frame in 0..8 {
            let next = draw(&mesh, &mut reference, 0., count)?;
            let actual = draw(&shared, &mut renderer, 0., count)?;
            blue[count - 1] += next[10 * 64 + 46][2] / 8.;
            for (i, (a, b)) in next.iter().zip(&actual).enumerate() {
                assert_eq!(a, b, "{count} lamps, frame {frame}, pixel {i}");
            }
        }
    }
    assert!(blue[1] > blue[0] + 0.2, "blue lamp response {blue:?}");
    // Two overlapping cutouts allow a second bounce between the sheets.
    // The resumed hit needs its own geometric normal for the sky MIS weight.
    let tilted = surface.map(|v| Vertex {
        position: [v.position[0], v.position[1], 1. + v.position[0] * 0.125],
        normal: Vec3::new(-0.125, 0., 1.).normalize().to_array(),
        uv: [1. - v.uv[0], v.uv[1]],
    });
    let layer_vertices = [surface, tilted].concat();
    let layers = Mesh::new(&ctx, &layer_vertices, &indices)?;
    // Cross the nine-row band limit with partial tiles on both axes.
    // The partial Local tiles must preserve the indirect contribution.
    let tall = ctx.create_texture(83, 397)?;
    let draw_tall = |depth| {
        render_surface(
            &tall,
            &layers,
            &mut Renderer3D::new(&ctx),
            0.,
            &lamps[..1],
            0.,
            depth,
            PathSampling::Stratified,
            &material,
        )
    };
    let tall_result = draw_tall(3)?;
    assert_ne!(tall_result, draw_tall(1)?);
    // For this near-pole normal, squaring the last component of the
    // tangent separately changes the length by one ULP. This can change
    // the next direction even though the visibility and material match.
    let near_pole = surface.map(|v| Vertex {
        normal: [0.000_907_189_45, -0.039_301_712, 0.999_226_9],
        ..v
    });
    let smooth = Mesh::new(&ctx, &near_pole, QUAD)?;
    let expanded = Mesh::new(
        &ctx,
        &QUAD
            .iter()
            .map(|&i| near_pole[i as usize])
            .collect::<Vec<_>>(),
        &[0, 1, 2, 3, 4, 5],
    )?;
    let expected_smooth = draw(&expanded, &mut reference, 0., 1)?;
    let actual_smooth = draw(&smooth, &mut renderer, 0., 1)?;
    for (i, (a, b)) in expected_smooth.iter().zip(&actual_smooth).enumerate() {
        assert_eq!(a, b, "near-pole cutout pixel {i}");
    }
    let render_layers = |depth| {
        draw_path(
            &layers,
            &mut Renderer3D::new(&ctx),
            0.,
            1,
            depth,
            PathSampling::Stratified,
        )
    };
    let full = render_layers(3)?;
    let short = render_layers(1)?;
    assert!(full.iter().zip(short).any(|(a, b)| a[2] > b[2] + 1e-5));
    // Switching samplers at 1 SPP must change both halves of the path.
    // The independent draw uses PCG for non-camera domains.
    let mut local = Renderer3D::new(&ctx);
    let mut general = Renderer3D::new(&ctx);
    let expanded = indices.map(|i| layer_vertices[i as usize]);
    let plain = Mesh::new(
        &ctx,
        &expanded,
        &std::array::from_fn::<_, 12, _>(|i| i as u32),
    )?;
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
        let expected = draw_path(&plain, &mut general, 0., 1, 3, sampling)?;
        let actual = draw_path(&layers, &mut local, 0., 1, 3, sampling)?;
        if frame == 1 || sampling == PathSampling::Independent {
            assert_ne!(expected, full);
        }
        for (i, (a, b)) in expected.iter().zip(actual).enumerate() {
            assert_eq!(*a, b, "{sampling:?} cutout pixel {i}");
        }
    }
    // A palette edit adds an emitting mesh. Its radiance can still be
    // visible after the last scatter, so a terminal occlusion test is invalid.
    let lit = draw(&shared, &mut reference, 1., 1)?;
    assert!(lit.iter().any(|v| v[1] >= 2.));
    let actual = draw(&mesh, &mut renderer, 1., 1)?;
    for (i, (a, b)) in lit.iter().zip(&actual).enumerate() {
        assert_eq!(a, b, "emissive pixel {i}");
    }
    ctx.check_validation()?;
    Ok(())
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
    let emitter = pbr::Material {
        color: [0., 0., 0., 1.],
        emissive: [1., 0., 0.],
        emissive_strength: 1.,
        metallic: 0.,
        specular: 0.,
        ..Default::default()
    };
    let mut renderer = Renderer3D::new(&ctx);
    let mut draw = |samples, offset: f32, filter: Option<RayFilter>| -> Result<Vec<[f32; 4]>> {
        let size = if filter.is_some() {
            [321, 181]
        } else {
            [17, 13]
        };
        let target = ctx.create_texture(size[0], size[1])?;
        let pixel = 6. * (view.vertical_fov * 0.5).tan() / size[1] as f32;
        let scene = pbr::Scene {
            atlas: &atlas,
            materials: std::slice::from_ref(&emitter),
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
                    filter,
                    single_frame: filter.is_some()
                        && !matches!(filter, Some(RayFilter::Rtxpt(RayModel::F))),
                    environment: [0., 1., 0.],
                    ..Default::default()
                },
                &[],
            )?
            .wait()?;
        Ok(device.read_f32(renderer.ray_output().ok_or("missing radiance")?)?)
    };
    // The strip is narrower than a pixel. The center ray either misses
    // it completely or sees only red, even with many lighting samples.
    for model in [RayModel::F, RayModel::Default] {
        for offset in [0., 0.25] {
            let filter = RayFilter::Rtxpt(model);
            let pixels = draw(64, offset, Some(filter))?;
            let c = pixels[90 * 321 + 160];
            assert!(
                (c[0] - 0.4).abs() < 0.06 && (c[1] - 0.6).abs() < 0.06,
                "lost Path coverage during {model:?} composition: {offset} {c:?}"
            );
        }
    }
    ctx.check_validation()?;
    Ok(())
}
#[test]
fn animated_mesh_emission_preserves_rr_history_and_relights_immediately() -> Result<()> {
    if std::env::var_os("TILEINK_DLSS_RR").is_none() {
        return Ok(());
    }
    let Some((ctx, device)) = device()? else {
        return Ok(());
    };
    let (atlas, upload) = pbr::Atlas::upload(&ctx, [])?;
    upload.wait()?;
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let size = [161, 97];
    let target = ctx.create_texture(size[0], size[1])?;
    for samples in [1, 4] {
        let mut renderer = Renderer3D::new(&ctx);
        let red = [1., 0., 0.];
        let blue = [0., 0., 1.];
        for (emissive, strength, roughness, cut, age) in [
            (red, 1., 0.6, false, 0),
            (red, 1., 0.6, false, 1),
            (red, 0., 0.6, false, 2),
            (red, 2., 0.6, false, 3),
            (blue, 1., 0.6, false, 4),
            // A simultaneous surface edit must win over a lighting edit.
            (blue, 0.5, 0.3, false, 0),
            (red, 1., 0.3, false, 1),
            (red, 0., 0.3, true, 0),
        ] {
            if cut {
                renderer.reset_history();
            }
            let scene = pbr::Scene {
                atlas: &atlas,
                materials: &[pbr::Material {
                    emissive,
                    emissive_strength: strength,
                    roughness,
                    color: [0., 0., 0., 1.],
                    metallic: 0.,
                    specular: 0.,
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
            scene
                .render_rays(
                    &mut renderer,
                    &target,
                    size,
                    View::default(),
                    pbr::RaySettings {
                        samples,
                        bounces: 2,
                        environment: [0.; 3],
                        filter: Some(RayFilter::Rtxpt(RayModel::F)),
                        ..Default::default()
                    },
                    &[
                        Light::lux([0., 0., 1.], [0.2; 3]),
                        Light::lux([1., 0., 1.], [0.1; 3]),
                    ],
                )?
                .wait()?;
            assert_eq!(
                renderer.ray_history_index(),
                Some(age),
                "{samples} SPP at strength {strength}"
            );
            assert_eq!(
                renderer.nee_at_history_index(),
                Some(age),
                "lost proposal history at {samples} SPP and strength {strength}"
            );
            let raw = device.read_f32(
                renderer
                    .ray_transport_output()
                    .ok_or("missing relit transport")?,
            )?;
            let center = raw[raw.len() / 2];
            for (got, expected) in center.into_iter().zip(emissive) {
                assert!(
                    (got - expected * strength).abs() < 0.001,
                    "{samples} SPP: {center:?}"
                );
            }
        }
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn local_path_filter_rebinds_camera_and_atlas_across_lighting_changes() -> Result<()> {
    check_local_filter_sources(TransportMode::Path)
}

#[test]
fn sparse_lighting_preserves_emission_and_cycles_odd_edges_before_rr() -> Result<()> {
    use pbr::RayLightingRate::{Full, Half, Quarter, ThreeQuarters};
    if std::env::var_os("TILEINK_DLSS_RR").is_none() {
        return Ok(());
    }
    let Some((ctx, device)) = device()? else {
        return Ok(());
    };
    let (atlas, upload) = pbr::Atlas::upload(&ctx, [])?;
    upload.wait()?;
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    // Use one light for the exact per-ray check. A second mesh emitter
    // changes the light distribution as sparse feedback accumulates.
    let material = pbr::Material {
        color: [1., 1., 1., 1.],
        metallic: 0.,
        specular: 0.,
        ..Default::default()
    };
    let scene = pbr::Scene {
        atlas: &atlas,
        instances: &[pbr::Instance {
            geometry: &chain,
            model: Mat4::IDENTITY,
            motion_id: 1,
            material: 0,
        }],
        materials: &[material],
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    let mut renderer = Renderer3D::new(&ctx);
    let size = [137, 97];
    let target = ctx.create_texture(size[0], size[1])?;
    let mut dense = Vec::new();
    for lighting_rate in [Full, ThreeQuarters, Half, Quarter, Full] {
        let mut visits = vec![0; (size[0] * size[1]) as usize];
        let quarters = lighting_rate.percent() / 25;
        for frame in 0..4 {
            scene
                .render_rays(
                    &mut renderer,
                    &target,
                    size,
                    View::default(),
                    pbr::RaySettings {
                        lighting_rate,
                        environment: [0.; 3],
                        filter: Some(RayFilter::Rtxpt(RayModel::F)),
                        ..Default::default()
                    },
                    &[Light::lux([0., 0., -1.], [4., 0., 0.])],
                )?
                .wait()?;
            assert_eq!(renderer.ray_history_index(), Some(frame));
            let input =
                device.read_f32(renderer.ray_transport_output().ok_or("missing transport")?)?;
            // RR jitter changes the view-dependent BRDF each frame.
            // Compare against the corresponding full-rate camera sample.
            if dense.len() == frame as usize {
                dense.push(input.clone());
            }
            let reference = &dense[frame as usize];
            for (i, pixel) in input.iter().enumerate() {
                assert!(
                    pixel[2] == 0. && pixel[3] == 1.,
                    "{lighting_rate:?} pixel {i} {pixel:?}"
                );
                if pixel[0] > 0. {
                    visits[i] += 1;
                    assert!(
                        (pixel[0] * quarters as f32 / 4. - reference[i][0]).abs() < 0.001,
                        "{lighting_rate:?} frame {frame} pixel {i} {pixel:?} vs {:?}",
                        reference[i]
                    );
                }
            }
            for y in (0..96).step_by(2) {
                for x in (0..136).step_by(2) {
                    let i = y * 137 + x;
                    assert_eq!(
                        [i, i + 1, i + 137, i + 138]
                            .into_iter()
                            .filter(|&p| input[p][0] > 0.)
                            .count() as u32,
                        quarters
                    );
                }
            }
        }
        assert!(visits.iter().all(|&v| v == quarters), "{lighting_rate:?}");
    }
    // Camera emission is deterministic even on the three skipped pixels.
    let emitter = pbr::Material {
        emissive: [0., 0., 1.],
        emissive_strength: 1.,
        ..Default::default()
    };
    let emitting = pbr::Scene {
        materials: &[emitter],
        ..scene
    };
    emitting
        .render_rays(
            &mut renderer,
            &target,
            size,
            View::default(),
            pbr::RaySettings {
                lighting_rate: Quarter,
                environment: [0.; 3],
                filter: Some(RayFilter::Rtxpt(RayModel::F)),
                ..Default::default()
            },
            &[],
        )?
        .wait()?;
    let input = device.read_f32(renderer.ray_transport_output().ok_or("missing transport")?)?;
    assert!(
        input
            .iter()
            .all(|p| (p[2] - 1.).abs() < 0.0001 && p[3] == 1.)
    );
    Ok(())
}

#[test]
fn local_shadow_keeps_thin_blockers_and_honors_light_only_exclusions() -> Result<()> {
    if std::env::var_os("TILEINK_DLSS_RR").is_none() {
        return Ok(());
    }
    let Some((ctx, device)) = device()? else {
        return Ok(());
    };
    let (atlas, mut receiver, verts) = textured_cutout(&ctx)?;
    receiver.maps[1] = receiver.maps[0].take();
    receiver.cutoff = None;
    receiver.specular = 0.;
    let glass = pbr::Material {
        metallic: 0.,
        transmission: 1.,
        thickness: 1.,
        ..Default::default()
    };
    let mesh = Mesh::new(&ctx, &verts, QUAD)?;
    let chain = LodChain::new(&mesh);
    let size = [96, 64];
    let target = ctx.create_texture(size[0], size[1])?;
    let mut renderer = Renderer3D::new(&ctx);
    // The light and the small occluder are outside the camera frustum. A
    // fractional reduction in the shadow distance skips the front sheet.
    let point = LightKind::Point {
        position: [3., 0., 2.],
    };
    let lights = [
        Light::new(point, [20., 0., 0.]),
        Light::new(point, [10., 0., 0.]),
    ];
    use pbr::RayVisibility::{All, CameraOnly, Secondary};
    for (z, excluded, ray_visibility, lit) in [
        (1.999, false, All, false),
        (1.999, true, All, true),
        (1.999, false, All, false),
        (2.001, false, All, true),
        (1.999, false, All, false),
        (1.999, false, CameraOnly, true),
        (1.999, false, Secondary, false),
        (1.999, true, Secondary, true),
    ] {
        let models = [
            Mat4::IDENTITY,
            Mat4::from_translation(Vec3::new(3., 0., z)) * Mat4::from_scale(Vec3::splat(0.01)),
            Mat4::from_translation(Vec3::X * 20.),
            Mat4::from_translation(Vec3::X * 40.),
        ];
        let instances = std::array::from_fn::<_, 4, _>(|i| pbr::Instance {
            geometry: &chain,
            model: models[i],
            motion_id: i as u64 + 1,
            material: i.min(2),
        });
        let shade = pbr::Material {
            exclude_from_nee: excluded,
            ray_visibility,
            double_sided: true,
            ..Default::default()
        };
        let scene = pbr::Scene {
            instances: &instances,
            materials: &[receiver.clone(), shade, glass.clone()],
            atlas: &atlas,
            msaa: Msaa::Off,
            max_error_pixels: 0.,
            max_transparent_layers: 1,
        };
        scene
            .render_rays(
                &mut renderer,
                &target,
                size,
                View::default(),
                pbr::RaySettings {
                    // Local activates the queued surface traversal with at least two bounces.
                    bounces: 2,
                    environment: [0.; 3],
                    filter: Some(RayFilter::Rtxpt(RayModel::F)),
                    ..Default::default()
                },
                &lights,
            )?
            .wait()?;
        let pixels =
            device.read_f32(renderer.ray_transport_output().ok_or("missing transport")?)?;
        for px in pixels {
            assert!(
                px[0].is_finite() && px[0] >= 0. && (px[0] > 0.) == lit && px[1..] == [0., 0., 1.],
                "z={z} excluded={excluded} visibility={ray_visibility:?} expected lit={lit}, got {px:?}"
            );
        }
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn sparse_lighting_finishes_the_camera_pass_on_partial_local_tiles() -> Result<()> {
    use pbr::RayLightingRate::{Full, Half, Quarter, ThreeQuarters};
    if std::env::var_os("TILEINK_DLSS_RR").is_none() {
        return Ok(());
    }
    let Some((ctx, device)) = device()? else {
        return Ok(());
    };
    // A mapped receiver, two off-camera solids and multiple lights select
    // the prepared-guide variant. Each band ends inside a 40x40 tile.
    let (atlas, mut receiver, verts) = textured_cutout(&ctx)?;
    receiver.maps[1] = receiver.maps[0].take();
    receiver.cutoff = None;
    receiver.specular = 0.;
    let glass = pbr::Material {
        metallic: 0.,
        transmission: 1.,
        thickness: 1.,
        ..Default::default()
    };
    let mesh = Mesh::new(&ctx, &verts, QUAD)?;
    let chain = LodChain::new(&mesh);
    let instances = [0, 1, 2].map(|id| pbr::Instance {
        geometry: &chain,
        model: Mat4::from_translation(Vec3::X * (id as f32 * 20.)),
        motion_id: id + 1,
        material: usize::from(id != 0),
    });
    let scene = pbr::Scene {
        instances: &instances,
        materials: &[receiver, glass],
        atlas: &atlas,
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    let mut renderer = Renderer3D::new(&ctx);
    let size = [137, 97];
    let target = ctx.create_texture(size[0], size[1])?;
    let lights = [
        Light::lux([0., 0., -1.], [4., 0., 0.]),
        Light::lux([0., 0., -1.], [2., 0., 0.]),
    ];
    for lighting_rate in [Full, Quarter, Half, ThreeQuarters] {
        let mut visits = vec![0; (size[0] * size[1]) as usize];
        for frame in 0..4 {
            scene
                .render_rays(
                    &mut renderer,
                    &target,
                    size,
                    View::default(),
                    pbr::RaySettings {
                        lighting_rate,
                        environment: [0.; 3],
                        filter: Some(RayFilter::Rtxpt(RayModel::F)),
                        ..Default::default()
                    },
                    &lights,
                )?
                .wait()?;
            assert_eq!(renderer.ray_history_index(), Some(frame));
            let input =
                device.read_f32(renderer.ray_transport_output().ok_or("missing transport")?)?;
            for (count, pixel) in visits.iter_mut().zip(input) {
                assert!(
                    pixel[0].is_finite() && pixel[0] >= 0. && pixel[1..] == [0., 0., 1.],
                    "unexpected temporary data in {lighting_rate:?} frame {frame} {pixel:?}"
                );
                *count += u32::from(pixel[0] > 0.);
            }
        }
        assert!(
            visits.iter().all(|&n| n == lighting_rate.percent() / 25),
            "{lighting_rate:?}"
        );
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
#[cfg(any(feature = "dx12", feature = "vulkan"))]
fn path_rr_uses_input_guides_and_reconstructs_the_entire_output() -> Result<()> {
    if std::env::var_os("TILEINK_DLSS_RR").is_none() {
        return Ok(());
    }
    let Some((ctx, device)) = device()? else {
        return Ok(());
    };
    let (atlas, upload) = pbr::Atlas::upload(&ctx, [])?;
    upload.wait()?;
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let scene = pbr::Scene {
        atlas: &atlas,
        instances: &[pbr::Instance {
            geometry: &chain,
            model: Mat4::IDENTITY,
            motion_id: 1,
            material: 0,
        }],
        materials: &[pbr::Material {
            color: [1.; 4],
            metallic: 0.,
            ..Default::default()
        }],
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    let settings = pbr::RaySettings {
        mode: TransportMode::Path,
        filter: Some(RayFilter::Rtxpt(RayModel::F)),
        ..Default::default()
    };
    use tileink::scene3d::SuperResolution as Scale;
    let mut renderer = Renderer3D::new(&ctx);
    let size = [640, 360];
    let out = (size[0], size[1]);
    let target = ctx.create_texture(size[0], size[1])?;
    let film = |v: &tileink::NativeTexture| v.size();
    let mut previous = None;
    for scale in [
        Scale::Dlaa,
        Scale::Quality,
        Scale::Balanced,
        Scale::Performance,
        Scale::Off,
    ] {
        renderer.set_super_resolution(scale);
        renderer.set_ray_metering(Some(pbr::RayMetering::default()))?;
        renderer.set_ray_display(pbr::RayDisplay {
            auto_exposure: Some([-4., 4.]),
            ..Default::default()
        })?;
        scene
            .render_rays(&mut renderer, &target, size, View::default(), settings, &[])?
            .wait()?;
        let input = film(renderer.ray_transport_output().unwrap());
        eprintln!("{scale:?}: {input:?} -> {out:?}");
        if matches!(scale, Scale::Dlaa | Scale::Off) {
            assert_eq!(input, out);
        } else if ctx.supports_scaled_ray_reconstruction() {
            let (w, h) = previous.unwrap();
            assert!(input.0 < w && input.1 < h, "missing RR resolution change");
        }
        previous = Some(input);
        assert_eq!(film(renderer.ray_output().unwrap()), out);
        assert_eq!(renderer.ray_history_index(), Some(0));
        renderer
            .render_ray_poses(&target, View::default(), &[])?
            .wait()?;
        assert_eq!(renderer.ray_history_index(), Some(1));
        let result = device.read_f32(renderer.ray_output().unwrap())?;
        assert_eq!(result.len(), (out.0 * out.1) as usize);
        assert!(result.iter().all(|p| p.iter().all(|v| v.is_finite())));
        assert!(result.last().unwrap()[0] > 0., "unwritten far corner");
        if scale == Scale::Quality {
            let mut reference =
                renderer.begin_ray_reference(View::default(), [639, 359], [1, 1])?;
            reference.advance(&renderer)?;
            let pixel = reference.inspect_pixel(&renderer, [639, 359], 0.1)?;
            assert_eq!(pixel.resolution, size);
            for layer in [
                pbr::RayView::Normal,
                pbr::RayView::Raw,
                pbr::RayView::RrFiltered,
            ] {
                renderer.set_ray_view(layer);
                renderer
                    .render_ray_poses(&target, View::default(), &[])?
                    .wait()?;
                let (thumb, values) = renderer.capture_ray_view(layer)?;
                assert_eq!(thumb.size(), out);
                assert_eq!(values.len(), result.len());
                assert!(values.iter().all(|p| p.iter().all(|v| v.is_finite())));
            }
            renderer.set_ray_view(pbr::RayView::Beauty);
        }
    }
    renderer.set_super_resolution(Scale::Performance);
    scene
        .render_rays(
            &mut renderer,
            &target,
            size,
            View::default(),
            pbr::RaySettings {
                filter: None,
                ..settings
            },
            &[],
        )?
        .wait()?;
    assert_eq!(film(renderer.ray_transport_output().unwrap()), out);
    assert_eq!(renderer.ray_history_index(), None);
    ctx.check_validation()?;
    Ok(())
}

#[test]
#[cfg(any(feature = "dx12", feature = "vulkan"))]
fn ray_display_queue_ahead_preserves_exposure_and_rr_across_edits() -> Result<()> {
    if std::env::var_os("TILEINK_DLSS_RR").is_none() {
        return Ok(());
    }
    let Some((ctx, device)) = device()? else {
        return Ok(());
    };
    let (atlas, upload) = pbr::Atlas::upload(&ctx, [])?;
    upload.wait()?;
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let scene = pbr::Scene {
        atlas: &atlas,
        instances: &[pbr::Instance {
            geometry: &chain,
            model: Mat4::IDENTITY,
            motion_id: 1,
            material: 0,
        }],
        materials: &[pbr::Material {
            color: [1.; 4],
            metallic: 0.,
            ..Default::default()
        }],
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    let settings = pbr::RaySettings {
        mode: TransportMode::Path,
        filter: Some(RayFilter::Rtxpt(RayModel::F)),
        ..Default::default()
    };
    let draw = |queued: bool| -> Result<_> {
        let mut renderer = Renderer3D::new(&ctx);
        let mut pending = None;
        let mut targets = Vec::new();
        for frame in 0..6 {
            // Change meter dimensions while the preceding frame is still in flight.
            let size = if frame < 4 { [137, 97] } else { [265, 129] };
            let target = ctx.create_texture(size[0], size[1])?;
            renderer.set_ray_display(pbr::RayDisplay {
                tone_map: pbr::RayToneMap::Hable,
                auto_exposure: match frame {
                    1 => Some([-2., -1.]),
                    3 => None,
                    _ => Some([-4., 6.]),
                },
            })?;
            let lights = [Light::lux(
                [0., 0., -1.],
                if frame < 2 {
                    [4., 0., 0.]
                } else {
                    [0., 0., 4.]
                },
            )];
            let result = if frame == 0 || frame == 4 {
                scene.render_rays(
                    &mut renderer,
                    &target,
                    size,
                    View::default(),
                    settings,
                    &lights,
                )?
            } else {
                renderer.render_ray_poses(&target, View::default(), &lights)?
            };
            targets.push(target);
            if queued {
                if let Some(previous) = pending.replace(result) {
                    previous.wait()?;
                }
            } else {
                result.wait()?;
            }
        }
        if let Some(last) = pending {
            last.wait()?;
        }
        let mut displays = Vec::new();
        for target in targets {
            displays.push(target.readback()?.readback()?.pixels);
        }
        assert_ne!(displays[0], displays[1], "exposure edit had no effect");
        let raw = device.read_f32(renderer.ray_transport_output().ok_or("missing radiance")?)?;
        assert!(raw.iter().any(|p| p[2] > p[0] + 0.1));
        Ok((
            raw,
            device.read_f32(renderer.ray_output().ok_or("missing RR")?)?,
            displays,
        ))
    };
    let serial = draw(false)?;
    let queued = draw(true)?;
    assert!(serial.0 == queued.0, "current radiance was overwritten");
    assert!(
        serial.1 == queued.1,
        "RR used a different color or guide frame"
    );
    for (frame, (expected, actual)) in serial.2.iter().zip(&queued.2).enumerate() {
        assert!(expected == actual, "display mismatch at frame {frame}");
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn local_keeps_sheet_sun_and_sky_in_rtxpt_input() -> Result<()> {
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
    let mut renderer = Renderer3D::new(&ctx);
    renderer.set_ray_environment(Some(sky))?;
    for frame in 0..2 {
        let submission = scene.render_rays(
            &mut renderer,
            &target,
            size,
            View::default(),
            pbr::RaySettings {
                mode: TransportMode::Path,
                filter: Some(RayFilter::Rtxpt(RayModel::F)),
                ..Default::default()
            },
            &[Light::lux([0., 0., -1.], [4., 0., 0.])],
        )?;
        assert!(submission.submissions.iter().any(|job| {
            job.pass_info()
                .is_some_and(|p| p.0 == "RTXPT Ray Reconstruction")
        }));
        submission.wait()?;
        assert_eq!(renderer.nee_at_history_index(), Some(frame));
    }
    // Check energy before reconstruction. RR treats differences in
    // variance as a change in the signal, particularly under a bright HDRI.
    let image = device.read_f32(renderer.ray_transport_output().ok_or("missing transport")?)?;
    let filtered = device.read_f32(renderer.ray_output().ok_or("missing RR output")?)?;
    let red = image.iter().map(|p| p[0]).sum::<f32>() / image.len() as f32;
    let blue = image.iter().map(|p| p[2]).sum::<f32>() / image.len() as f32;
    let composed = filtered.iter().map(|p| p[0]).sum::<f32>() / filtered.len() as f32;
    // The combined HDR image reaches RR with both light sources.
    assert!(composed.is_finite() && composed > 0.1);
    assert!(
        red > 0.1 && blue > 0.01,
        "sheet lost its sun or sky {red} {blue}"
    );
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
                filter: Some(RayFilter::Rtxpt(RayModel::F)),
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
    for (sdk, filter) in [("TILEINK_DLSS_RR", RayFilter::Rtxpt(RayModel::F))] {
        if std::env::var_os(sdk).is_none() {
            continue;
        }
        let mut renderer = Renderer3D::new(&ctx);
        assert_eq!(renderer.ray_entry(), None);
        // The number of lights does not determine atlas ownership. Test
        // relighting without a separate visibility pass, then add and remove
        // a consumer that needs it. Retain the second pose in both layouts.
        for (count, entry, path_guiding) in [
            (1, PathEntry::Compute, false),
            (2, PathEntry::RayGeneration, false),
            (1, PathEntry::Compute, false),
            (2, PathEntry::Compute, true),
            (1, PathEntry::Compute, false),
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
                        path_guiding,
                        filter: Some(filter),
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
                assert!(has("Ray transport"));
                assert_eq!(has("Primary visibility"), path_guiding);
                frame.wait()?;
                assert_eq!(renderer.ray_history_index(), Some(pose));
                // A two-sun Path pass may still support the requested entry.
                if entry == PathEntry::Compute {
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
