//! Exercise the production radiance dispatch on real ray-query devices.
use super::*;
use tileink::scene3d::{Msaa, pbr};

fn moments(image: &[[f32; 4]], channel: usize) -> (f32, f32) {
    assert!(
        image
            .iter()
            .all(|p| p[3] == 1. && p[..3].iter().all(|x| x.is_finite() && *x >= 0.))
    );
    let n = image.len() as f32;
    let mean = image.iter().map(|p| p[channel]).sum::<f32>() / n;
    let variance = image
        .iter()
        .map(|p| (p[channel] - mean).powi(2))
        .sum::<f32>()
        / n;
    (mean, variance)
}

#[test]
fn restir_pt_retains_both_mis_techniques_and_rejects_stale_history() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let (atlas, job) = pbr::Atlas::upload(&ctx, [])?;
    job.wait()?;
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let materials = [pbr::Material {
        color: [1.; 4],
        metallic: 0.,
        specular: 0.,
        roughness: 0.8,
        ..Default::default()
    }];
    let instances = [pbr::Instance {
        geometry: &chain,
        motion_id: 1,
        material: 0,
        model: Mat4::from_translation(0.5 * Vec3::Z),
    }];
    let scene = pbr::Scene {
        instances: &instances,
        materials: &materials,
        atlas: &atlas,
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    let mut cache = QueryCache::new(&d);
    let view = scene.queries(&mut cache, |_| QueryFlags::default())?;
    // Both dimensions have partial workgroups. The two suns have disjoint
    // spectra and only the complementary escape plus sky NEE supply blue.
    let mut hits = GpuVisibility::new(&d, [135, 101])?;
    hits.set_materials(&atlas, &materials)?;
    let sun = |c| {
        Light::new(
            LightKind::Directional {
                direction: [0., 0., 1.],
            },
            c,
        )
    };
    let pi = std::f32::consts::PI;
    let mut lights = GpuLights::new(&d, &[sun([pi, 0., 0.]), sun([0., pi, 0.])])?;
    lights.set_environment(Some(GpuEnvironment::from_latlong(
        &d,
        [1, 1],
        &[[0., 0., 1.]],
    )?))?;
    let mut path = GpuTransport::new(&hits)?;
    path.sampling = PathSampling::Stratified;
    path.schedule = PathSchedule::Local;
    let mut capture = |pt, frame, generation| -> Result<_> {
        hits.run(
            view,
            PrimaryCamera {
                generation,
                ..Default::default()
            },
        )?
        .wait()?;
        path.restir_pt = pt;
        path.render(
            view,
            &hits,
            &lights,
            TransportSettings {
                frame,
                rays: ReferenceSettings {
                    samples: 1,
                    max_bounces: 2,
                    ..Default::default()
                },
                ..Default::default()
            },
        )?
        .wait()?;
        Ok(d.read_f32(path.output().ok_or("missing path image")?)?)
    };
    let independent = capture(None, 3, 0)?;
    let temporal = Some(RestirPtEnhanced {
        max_history: 8,
        spatial_reuse: false,
    });
    // Use the identical stateless NEE proposal for the reset comparison.
    // Independent paths additionally resample receiver-local candidates.
    let base = capture(temporal, 3, 0)?;
    for f in 0..3 {
        capture(temporal, f, 1)?;
    }
    let reused = capture(temporal, 3, 1)?;
    assert_ne!(reused, base);
    assert_eq!(
        capture(temporal, 3, 2)?,
        base,
        "repeated frame reused old energy"
    );
    capture(temporal, 2, 2)?;
    assert_eq!(
        capture(temporal, 3, 3)?,
        base,
        "cut kept a previous reservoir"
    );
    let pt = Some(RestirPtEnhanced {
        max_history: 20,
        spatial_reuse: true,
    });
    let spatial = capture(pt, 0, 4)?;
    for f in 1..5 {
        capture(pt, f, 4)?;
    }
    let combined = capture(pt, 5, 4)?;
    for channel in 0..3 {
        let (mean, variance) = moments(&base, channel);
        assert!((moments(&independent, channel).0 - mean).abs() < 0.09 * mean);
        assert!(
            mean > 0.8,
            "missing original emitter channel {channel}: {mean}"
        );
        for (name, frame) in [
            ("temporal", &reused),
            ("spatial", &spatial),
            ("combined", &combined),
        ] {
            let (avg, var) = moments(frame, channel);
            assert!(
                (avg - mean).abs() < 0.09 * mean,
                "{name} channel {channel} {mean} -> {avg}"
            );
            if channel < 2 {
                assert!(var < 0.85 * variance, "{name} variance {variance} -> {var}");
            }
        }
    }
    assert_eq!(path.restir_history_index(), Some(5));
    ctx.check_validation()?;
    Ok(())
}

// Thin coplanar strips make a change of primitive almost certain under
// subpixel jitter. A third of the middle region is also uncovered by
// motion of a foreground slab. The two spectra let us measure variance
// without comparing a single random pixel or relying on camera history.
#[test]
fn restir_pt_reprojects_microtriangles_and_newly_uncovered_receivers() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let (atlas, job) = pbr::Atlas::upload(&ctx, [])?;
    job.wait()?;
    const W: u32 = 128;
    const H: u32 = 67;
    let mut strips = Vec::new();
    let mut indices = Vec::new();
    for i in 0..=W * 8 {
        let x = i as f32 / (4 * W) as f32 - 1.;
        for y in [-2., 2.] {
            strips.push(Vertex {
                position: [x, y, 0.],
                ..vertices()[0]
            });
        }
        if i != 0 {
            let k = 2 * i;
            indices.extend([k - 2, k, k + 1, k + 1, k - 1, k - 2]);
        }
    }
    let mesh = Mesh::new(&ctx, &strips, &indices)?;
    let wall = LodChain::new(&mesh);
    let slab = Mesh::new(&ctx, &vertices(), QUAD)?;
    let front = LodChain::new(&slab);
    let materials = [[1.; 4], [0., 0., 1., 1.]].map(|color| pbr::Material {
        color,
        metallic: 0.,
        specular: 0.,
        roughness: 0.7,
        ..Default::default()
    });
    let sun = |c| {
        Light::new(
            LightKind::Directional {
                direction: [0., 0., 1.],
            },
            c,
        )
    };
    let lights = GpuLights::new(&d, &[sun([3., 0., 1.]), sun([0., 1., 1.])])?;
    let mut cache = QueryCache::new(&d);
    let mut hits = GpuVisibility::new(&d, [W, H])?;
    hits.enable_secondary_motion();
    hits.set_materials(&atlas, &materials)?;
    let mut path = GpuTransport::new(&hits)?;
    path.sampling = PathSampling::Stratified;
    path.schedule = PathSchedule::Local;
    path.restir_pt = Some(RestirPtEnhanced {
        max_history: 1,
        spatial_reuse: false,
    });
    let mut capture = |frame: u32, generation| -> Result<_> {
        let x = if frame == 0 { -0.2 } else { 0.2 };
        let instances = [
            pbr::Instance {
                geometry: &wall,
                motion_id: 1,
                material: 0,
                model: Mat4::from_translation(0.75 * Vec3::Z),
            },
            pbr::Instance {
                geometry: &front,
                motion_id: 2,
                material: 1,
                model: Mat4::from_translation(Vec3::new(x, 0., 0.25))
                    * Mat4::from_scale(Vec3::new(0.035, 1., 1.)),
            },
        ];
        let scene = pbr::Scene {
            instances: &instances,
            materials: &materials,
            atlas: &atlas,
            msaa: Msaa::Off,
            max_error_pixels: 0.,
            max_transparent_layers: 1,
        };
        let view = scene.queries(&mut cache, |_| QueryFlags::default())?;
        hits.run(
            view,
            PrimaryCamera {
                generation,
                ..Default::default()
            },
        )?
        .wait()?;
        path.render(
            view,
            &hits,
            &lights,
            TransportSettings {
                frame,
                rays: ReferenceSettings {
                    samples: 1,
                    max_bounces: 2,
                    ..Default::default()
                },
                ..Default::default()
            },
        )?
        .wait()?;
        Ok(d.read_f32(path.output().ok_or("no transport")?)?)
    };
    let before = capture(0, 0)?;
    let after = capture(1, 0)?;
    let fresh = capture(1, 1)?;
    let crop = |pixels: &[[f32; 4]], range: std::ops::Range<usize>| -> Vec<_> {
        pixels
            .as_chunks::<{ W as usize }>()
            .0
            .iter()
            .flat_map(|row| row[range.clone()].iter().copied())
            .collect()
    };
    assert!(crop(&before, 44..57).iter().all(|p| p[0] + p[1] < 1e-4));
    for area in [4..36, 44..57] {
        let (mean, var) = moments(&crop(&fresh, area.clone()), 0);
        let (m, v) = moments(&crop(&after, area.clone()), 0);
        assert!(
            mean > 0.5 && (m - mean).abs() < mean * 0.12,
            "{area:?} mean {mean} -> {m}"
        );
        assert!(v < var * 0.8, "{area:?} variance {var} -> {v}");
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn restir_pt_color_survives_partial_spectral_overlap() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let (atlas, job) = pbr::Atlas::upload(&ctx, [])?;
    job.wait()?;
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    // Every spatial tile straddles red and white paint. Both see a
    // red sun. Only one can reflect the blue sky. A blue path that
    // is black at its partner must not change the average hue.
    let materials = [[1.; 4], [1., 0., 0., 1.]].map(|color| pbr::Material {
        color,
        metallic: 0.,
        specular: 0.,
        roughness: 0.8,
        ..Default::default()
    });
    let instances: Vec<_> = (0..64)
        .map(|i| pbr::Instance {
            geometry: &chain,
            motion_id: i as u64 + 1,
            material: i % 2,
            model: Mat4::from_translation(Vec3::new((i as f32 + 0.5) / 32. - 1., 0., 0.5))
                * Mat4::from_scale(Vec3::new(1. / 256., 1., 1.)),
        })
        .collect();
    let scene = pbr::Scene {
        instances: &instances,
        materials: &materials,
        atlas: &atlas,
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    let mut cache = QueryCache::new(&d);
    let view = scene.queries(&mut cache, |_| QueryFlags::default())?;
    let mut hits = GpuVisibility::new(&d, [256, 512])?;
    hits.set_materials(&atlas, &materials)?;
    hits.run(view, PrimaryCamera::default())?.wait()?;
    let mut lights = GpuLights::new(
        &d,
        &[Light::new(
            LightKind::Directional {
                direction: [0., 0., 1.],
            },
            [std::f32::consts::PI, 0., 0.],
        )],
    )?;
    lights.set_environment(Some(GpuEnvironment::from_latlong(
        &d,
        [1, 1],
        &[[0., 0., 3.]],
    )?))?;
    let mut path = GpuTransport::new(&hits)?;
    path.sampling = PathSampling::Stratified;
    let mut capture = |pt| -> Result<_> {
        path.restir_pt = pt;
        path.render(
            view,
            &hits,
            &lights,
            TransportSettings {
                rays: ReferenceSettings {
                    samples: 1,
                    max_bounces: 2,
                    ..Default::default()
                },
                ..Default::default()
            },
        )?
        .wait()?;
        Ok(d.read_f32(path.output().ok_or("missing path image")?)?
            .as_chunks::<8>()
            .0
            .iter()
            .flat_map(|tile| tile[..4].iter().copied())
            .collect::<Vec<_>>())
    };
    let reference = capture(None)?;
    let reused = capture(Some(RestirPtEnhanced {
        spatial_reuse: true,
        max_history: 0,
    }))?;
    for c in [0, 2] {
        let a = moments(&reference, c).0;
        let b = moments(&reused, c).0;
        assert!(
            a > 0.8 && (b - a).abs() < 0.02 * a,
            "channel {c}: {a} -> {b}"
        );
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn restir_pt_replays_the_mirror_prefix_and_survives_a_light_change() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let (atlas, job) = pbr::Atlas::upload(&ctx, [])?;
    job.wait()?;
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let materials = [
        pbr::Material {
            metallic: 1.,
            roughness: 0.,
            ..Default::default()
        },
        pbr::Material {
            color: [0.25, 0.5, 0.75, 1.],
            metallic: 0.,
            specular: 0.,
            ..Default::default()
        },
    ];
    let instances = [0, 1].map(|j| pbr::Instance {
        motion_id: 1 + j as u64,
        geometry: &chain,
        material: j,
        model: Mat4::from_translation(Vec3::Z * [0.5, -0.5][j]),
    });
    let scene = pbr::Scene {
        instances: &instances,
        materials: &materials,
        atlas: &atlas,
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    let mut cache = QueryCache::new(&d);
    let view = scene.queries(&mut cache, |_| QueryFlags::default())?;
    let mut hits = GpuVisibility::new(&d, [17, 13])?;
    hits.set_materials(&atlas, &materials)?;
    let camera = PrimaryCamera {
        view_projection: Mat4::from_scale(Vec3::new(1000., 1000., 1.)),
        ..Default::default()
    };
    let bright = GpuLights::new(
        &d,
        &[Light::new(
            LightKind::Point { position: [0.; 3] },
            [std::f32::consts::PI * 0.25; 3],
        )],
    )?;
    let dark = GpuLights::new(&d, &[])?;
    let mut path = GpuTransport::new(&hits)?;
    path.sampling = PathSampling::Stratified;
    path.restir_pt = Some(RestirPtEnhanced::default());
    // Only a delta reflection sees the diffuse relay, which receives pi
    // irradiance. Reusing a direct-only reservoir would yield black.
    for (i, lighting) in [&bright, &bright, &dark, &bright].into_iter().enumerate() {
        hits.run(view, camera)?.wait()?;
        path.render(
            view,
            &hits,
            lighting,
            TransportSettings {
                frame: i as u32,
                rays: ReferenceSettings {
                    samples: 1,
                    max_bounces: 1,
                    ..Default::default()
                },
                ..Default::default()
            },
        )?
        .wait()?;
        assert_eq!(path.restir_history_index(), Some(u32::from(i == 1)));
        for pixel in d.read_f32(path.output().unwrap())? {
            for (j, c) in pixel[..3].iter().enumerate() {
                let expected = if i == 2 { 0. } else { materials[1].color[j] };
                assert!((c - expected).abs() < 0.0002, "frame {i} {pixel:?}");
            }
        }
    }

    // The same reflected segment crosses an analytic panel, then
    // terminates on an emissive mesh. Both contributions must survive.
    let panel = GpuLights::new(
        &d,
        &[Light::new(
            LightKind::Rectangle {
                center: [0.; 3],
                edge_u: [1., 0., 0.],
                edge_v: [0., 1., 0.],
            },
            [1., 0., 0.],
        )],
    )?;
    let mut emit = materials.clone();
    emit[1].emissive = [0., 1., 0.];
    emit[1].emissive_strength = 1.;
    hits.set_materials(&atlas, &emit)?;
    for i in 4..6 {
        hits.run(view, camera)?.wait()?;
        path.render(
            view,
            &hits,
            &panel,
            TransportSettings {
                frame: i,
                rays: ReferenceSettings {
                    samples: 1,
                    max_bounces: 1,
                    ..Default::default()
                },
                ..Default::default()
            },
        )?
        .wait()?;
        assert_eq!(path.restir_history_index(), Some(i - 4));
        for pixel in d.read_f32(path.output().unwrap())? {
            for (value, expected) in pixel.into_iter().zip([1., 1., 0., 1.]) {
                assert!(
                    (value - expected).abs() < 0.0002,
                    "panel + emission frame {i} {pixel:?}"
                );
            }
        }
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn restir_pt_edits_keep_acceleration_structures_and_release_history() -> Result<()> {
    use tileink::scene3d::{Renderer3D, View};
    let Some((ctx, device)) = device()? else {
        return Ok(());
    };
    let (atlas, upload) = pbr::Atlas::upload(&ctx, [])?;
    upload.wait()?;
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let geometry = LodChain::new(&mesh);
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &[pbr::Material {
            metallic: 0.,
            ..Default::default()
        }],
        instances: &[pbr::Instance {
            geometry: &geometry,
            material: 0,
            motion_id: 1,
            model: Mat4::IDENTITY,
        }],
        msaa: Msaa::Off,
        max_transparent_layers: 1,
        max_error_pixels: 0.,
    };
    let size = [51, 33];
    let target = ctx.create_texture(size[0], size[1])?;
    let mut renderer = Renderer3D::new(&ctx);
    let mut capture = |limit: Option<u32>, expected_history| -> Result<_> {
        let frame = scene.render_rays(
            &mut renderer,
            &target,
            size,
            View::default(),
            pbr::RaySettings {
                schedule: PathSchedule::Local,
                restir_pt: limit.map(|max_history| RestirPtEnhanced {
                    max_history,
                    spatial_reuse: true,
                }),
                ..Default::default()
            },
            &[Light::lux([0., 0., -1.], [2.; 3])],
        )?;
        let bytes = frame.stats.surface_bytes;
        frame.wait()?;
        assert_eq!(renderer.restir_history_index(), expected_history);
        let builds = renderer.ray_scene().unwrap().stats().mesh_builds;
        let linear = renderer.ray_transport_output().unwrap();
        assert!(std::ptr::eq(linear, renderer.ray_output().unwrap()));
        Ok((builds, bytes, device.read_f32(linear)?))
    };
    let (builds, minimal, base) = capture(None, None)?;
    assert_eq!(builds, 1);
    let with_history = minimal + u64::from(size[0]) * u64::from(size[1]) * 128;
    for (limit, history, expected) in [
        (Some(1), Some(0), with_history),
        (Some(1), Some(1), with_history),
        (Some(8), Some(0), with_history),
        (Some(0), None, minimal),
        (None, None, minimal),
    ] {
        let (builds, used, image) = capture(limit, history)?;
        assert_eq!((builds, used), (0, expected));
        if limit.is_none() {
            assert_eq!(image, base);
        }
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn restir_pt_resamples_indirect_light_without_inventing_primary_color() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let (atlas, job) = pbr::Atlas::upload(&ctx, [])?;
    job.wait()?;
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let materials = [pbr::Material {
        color: [1.; 4],
        metallic: 0.,
        specular: 0.,
        roughness: 0.8,
        ..Default::default()
    }];
    let instances = [0.5, -0.5]
        .into_iter()
        .enumerate()
        .map(|(i, z)| pbr::Instance {
            motion_id: i as u64 + 1,
            geometry: &chain,
            material: 0,
            model: Mat4::from_translation(Vec3::Z * z),
        })
        .collect::<Vec<_>>();
    let scene = pbr::Scene {
        instances: &instances,
        materials: &materials,
        atlas: &atlas,
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    let mut cache = QueryCache::new(&d);
    let view = scene.queries(&mut cache, |_| QueryFlags::default())?;
    let mut hits = GpuVisibility::new(&d, [141, 109])?;
    hits.set_materials(&atlas, &materials)?;
    let mut path = GpuTransport::new(&hits)?;
    path.sampling = PathSampling::Stratified;
    let camera = PrimaryCamera {
        view_projection: Mat4::from_scale(Vec3::new(20., 20., 1.)),
        ..Default::default()
    };
    // Both lamps face the rear plane. A direct-only estimator cannot
    // change the red and green variance, even if it retains the native GI.
    let lamp = |e| {
        Light::new(
            LightKind::Spot {
                position: [0.; 3],
                direction: [0., 0., -1.],
                inner_angle: 0.8,
                outer_angle: 1.4,
            },
            e,
        )
    };
    let lights = GpuLights::new(&d, &[lamp([1., 0., 0.]), lamp([0., 1., 0.])])?;
    let mut draw = |restir_pt, max_bounces| -> Result<_> {
        hits.run(view, camera)?.wait()?;
        path.restir_pt = restir_pt;
        path.render(
            view,
            &hits,
            &lights,
            TransportSettings {
                frame: 2,
                rays: ReferenceSettings {
                    samples: 1,
                    max_bounces,
                    ..Default::default()
                },
                ..Default::default()
            },
        )?
        .wait()?;
        Ok(d.read_f32(path.output().unwrap())?)
    };
    let reuse = Some(RestirPtEnhanced {
        max_history: 0,
        spatial_reuse: true,
    });
    let primary = draw(reuse, 0)?;
    let native = draw(None, 1)?;
    let shifted = draw(reuse, 1)?;
    assert!(primary.iter().all(|s| s[..3] == [0.; 3]));
    assert_eq!(path.restir_history_index(), None);
    for channel in 0..2 {
        let (m, v) = moments(&native, channel);
        let (n, u) = moments(&shifted, channel);
        assert!(
            m > 0.01 && (m - n).abs() < m * 0.08,
            "indirect energy {m} -> {n}"
        );
        assert!(u < v * 0.85, "indirect variance {v} -> {u}");
    }
    assert!(shifted.iter().all(|s| s[2] == 0.));
    ctx.check_validation()?;
    Ok(())
}
