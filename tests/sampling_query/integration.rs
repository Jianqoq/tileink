//! Analytic tests exercise the actual frame integrator in scene-linear units.
use super::*;
use tileink::scene3d::{Msaa, pbr};

#[test]
fn ray_display_meters_linear_output_without_changing_it() -> Result<()> {
    use tileink::scene3d::{
        Renderer3D, View,
        pbr::{RayDisplay, RayToneMap},
    };
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mut renderer = Renderer3D::new(&ctx);
    for limits in [[2., -2.], [0., f32::NAN], [f32::NEG_INFINITY, 0.]] {
        assert!(
            renderer
                .set_ray_display(RayDisplay {
                    auto_exposure: Some(limits),
                    ..Default::default()
                })
                .is_err()
        );
    }
    let (atlas, job) = pbr::Atlas::upload(&ctx, [])?;
    job.wait()?;
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &[pbr::Material {
            emissive: [1., 0.5, 0.25],
            emissive_strength: 0.05,
            ..Default::default()
        }],
        instances: &[pbr::Instance {
            motion_id: 1,
            model: Mat4::from_scale(Vec3::splat(0.2)),
            material: 0,
            geometry: &chain,
        }],
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    // Non-power-of-two input with a partial 16x16 tile in the metering grid.
    let size = [43, 13];
    let target = ctx.create_texture(size[0], size[1])?;
    let mut original = None;
    let mut tracker = None;
    let mut meter_ids = None;
    for (tone_map, auto_exposure) in [
        (RayToneMap::Aces, None),
        (RayToneMap::Hable, Some([-4., 6.])),
        (RayToneMap::Hable, Some([-1., 1.])),
        (RayToneMap::Aces, Some([0., 0.])),
        (RayToneMap::Hable, None),
        (RayToneMap::Hable, Some([-4., 6.])),
    ] {
        renderer.set_ray_display(RayDisplay {
            tone_map,
            auto_exposure,
        })?;
        // Start after the fixed-exposure frame has allocated the rest of the view.
        if auto_exposure.is_some() {
            tracker.get_or_insert_with(|| ctx.track_allocations());
        }
        let settings = pbr::RaySettings {
            exposure: 0.6,
            bounces: 0,
            environment: [0.002; 3],
            single_frame: true,
            ..Default::default()
        };
        scene
            .render_rays(&mut renderer, &target, size, View::default(), settings, &[])?
            .wait()?;
        if let Some(tracker) = &tracker {
            let live = tracker.snapshot().live;
            let ids = [[2, 1, 1], [1, 1, 1]].map(|extent| {
                live.iter()
                    .find(|a| a.kind == tileink::AllocationKind::Texture && a.extent == extent)
                    .expect("missing persistent exposure texture")
                    .id
            });
            assert_eq!(*meter_ids.get_or_insert(ids), ids);
        }
        let hdr = d.read_f32(renderer.ray_output().unwrap())?;
        assert!(hdr.iter().any(|c| c[0] > 0.04) && hdr.iter().any(|c| c[0] < 0.003));
        assert_eq!(original.get_or_insert_with(|| hdr.clone()), &hdr);
        let luminance = |x: usize, y: usize| {
            let p = hdr[y * 43 + x];
            0.299 * p[0] + 0.587 * p[1] + 0.114 * p[2]
        };
        let mut log = 0.;
        for j in 0..8 {
            for i in 0..32 {
                let u = (i as f32 + 0.5) * 43. / 32. - 0.5;
                let v = (j as f32 + 0.5) * 13. / 8. - 0.5;
                let (x, y) = (u as usize, v as usize);
                let row = |k| luminance(x, k) * (1. - u.fract()) + luminance(x + 1, k) * u.fract();
                let value = row(y) * (1. - v.fract()) + row(y + 1) * v.fract();
                log += value.max(0.0001).log2() / (32. * 8.);
            }
        }
        let stops = auto_exposure.map_or(settings.exposure, |[lo, hi]| {
            ((0.042_f32.log2() - log).clamp(lo, hi) + settings.exposure).clamp(-6., 6.)
        });
        let pixels = target.readback()?.readback()?.pixels;
        for (src, dst) in hdr.iter().zip(pixels) {
            let x = src[0] * stops.exp2();
            let mapped = match tone_map {
                RayToneMap::Aces => x * (2.51 * x + 0.03) / (x * (2.43 * x + 0.59) + 0.14),
                RayToneMap::Hable => {
                    let response = |v: f32| {
                        (v * (0.22 * v + 0.03) + 0.002) / (v * (0.22 * v + 0.3) + 0.06) - 1. / 30.
                    };
                    response(2. * x) / response(5.1)
                }
            };
            let encoded = if mapped <= 0.003_130_8 {
                12.92 * mapped
            } else {
                1.055 * mapped.powf(1. / 2.4) - 0.055
            };
            let expected = (255. * encoded).round() as u8;
            assert!(
                dst.to_le_bytes()[0].abs_diff(expected) <= 1,
                "{tone_map:?} at {stops}: {dst:#x} vs {expected}"
            );
        }
    }
    // Toggle the histogram on an existing view. Both auto limits set to the
    // same value must reproduce that fixed EV, including the 0.6 compensation.
    drop(tracker);
    let mut baseline = None;
    for (histogram, limits, exposure) in [
        (true, Some([-1., -1.]), 0.6),
        (true, None, -0.4),
        (true, Some([-1., -1.]), 0.6),
        (false, None, -0.4),
    ] {
        renderer.set_ray_metering(histogram.then_some(pbr::RayMetering::default()))?;
        renderer.set_ray_display(RayDisplay {
            tone_map: RayToneMap::Aces,
            auto_exposure: limits,
        })?;
        let settings = pbr::RaySettings {
            exposure,
            bounces: 0,
            environment: [0.002; 3],
            single_frame: true,
            ..Default::default()
        };
        scene
            .render_rays(&mut renderer, &target, size, View::default(), settings, &[])?
            .wait()?;
        let values = target.readback()?.readback()?.pixels;
        assert_eq!(&*baseline.get_or_insert_with(|| values.clone()), &values);
        assert_eq!(
            original.as_ref().unwrap(),
            &d.read_f32(renderer.ray_output().unwrap())?
        );
    }
    // A changing sky rebuilds the transport bindings, not the adapting
    // eye. On a hard cut the caller can still choose to snap immediately.
    renderer.set_ray_display(RayDisplay {
        auto_exposure: Some([-4., 4.]),
        ..Default::default()
    })?;
    renderer.set_ray_metering(Some(pbr::RayMetering {
        adaptation: Some(pbr::EyeAdaptation {
            frame_interval: Some(std::time::Duration::from_millis(100)),
            ..Default::default()
        }),
        ..Default::default()
    }))?;
    let sky = |r: &mut Renderer3D, value: f32| -> Result<u8> {
        let settings = pbr::RaySettings {
            environment: [value; 3],
            bounces: 0,
            ..Default::default()
        };
        scene
            .render_rays(r, &target, size, View::default(), settings, &[])?
            .wait()?;
        Ok(target.readback()?.readback()?.pixels[0].to_le_bytes()[0])
    };
    sky(&mut renderer, 0.002)?;
    let adapting = sky(&mut renderer, 0.25)?;
    renderer.reset_ray_exposure();
    let settled = sky(&mut renderer, 0.25)?;
    assert!(
        adapting > settled.saturating_add(50),
        "{adapting} vs {settled}"
    );
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn live_view_tracks_material_and_light_edits_and_rejects_stale_output() -> Result<()> {
    use tileink::scene3d::{Renderer3D, View};
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let (atlas, job) = pbr::Atlas::upload(&ctx, [])?;
    job.wait()?;
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let mut renderer = Renderer3D::new(&ctx);
    let target = ctx.create_texture(17, 13)?;
    let mut config = pbr::RaySettings {
        environment: [0.; 3],
        bounces: 0,
        ..Default::default()
    };
    for (mode, red, scale) in [
        (TransportMode::Path, 0.4, 1.),
        (TransportMode::Path, 0.8, 1.),
        (TransportMode::Path, 0.8, 0.5),
    ] {
        let materials = [pbr::Material {
            color: [red, 0.25, 0., 1.],
            metallic: 0.,
            specular: 0.,
            ..Default::default()
        }];
        let scene = pbr::Scene {
            atlas: &atlas,
            materials: &materials,
            instances: &[pbr::Instance {
                motion_id: 1,
                model: Mat4::IDENTITY,
                material: 0,
                geometry: &chain,
            }],
            msaa: Msaa::Off,
            max_error_pixels: 0.,
            max_transparent_layers: 1,
        };
        config.mode = mode;
        let lights = [Light::lux([0., 0., -1.], [scale * std::f32::consts::PI; 3])];
        let frame = scene.render_rays(
            &mut renderer,
            &target,
            [17, 13],
            View::default(),
            config,
            &lights,
        )?;
        frame.wait()?;
        let image = d.read_f32(renderer.ray_output().unwrap())?;
        assert!(
            (image[110][0] - red * scale).abs() < 0.001,
            "{:?}",
            image[110]
        );
        assert!(
            scene
                .render_rays(
                    &mut renderer,
                    &target,
                    [17, 13],
                    View::default(),
                    pbr::RaySettings {
                        samples: 0,
                        ..config
                    },
                    &lights
                )
                .is_err()
        );
        assert!(renderer.ray_output().is_none());
    }
    Ok(())
}

#[test]
fn live_environment_rotation_invalidates_output_and_survives_resize() -> Result<()> {
    use tileink::scene3d::{Renderer3D, View};
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let (atlas, job) = pbr::Atlas::upload(&ctx, [])?;
    job.wait()?;
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &[pbr::Material::default()],
        instances: &[pbr::Instance {
            motion_id: 1,
            model: Mat4::from_translation(Vec3::X * 100.),
            material: 0,
            geometry: &chain,
        }],
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    let mut renderer = Renderer3D::new(&ctx);
    let config = pbr::RaySettings {
        environment: [0., 0., 3.],
        ..Default::default()
    };
    let draw = |renderer: &mut Renderer3D, n| -> Result<[f32; 4]> {
        let target = ctx.create_texture(n, n)?;
        scene
            .render_rays(renderer, &target, [n, n], View::default(), config, &[])?
            .wait()?;
        let image = d.read_f32(renderer.ray_output().unwrap())?;
        Ok(image[image.len() / 2])
    };
    let sky = GpuEnvironment::from_latlong(&d, [2, 1], &[[8., 0., 0.], [0., 2., 0.]])?;
    renderer.set_ray_environment(Some(sky.clone()))?;
    assert_eq!(draw(&mut renderer, 9)?, [0., 2., 0., 1.]);
    renderer.set_ray_environment(Some(sky.rotated([0., 1., 0., 0.])?))?;
    assert!(renderer.ray_output().is_none());
    assert_eq!(draw(&mut renderer, 9)?, [8., 0., 0., 1.]);
    renderer.set_ray_environment(Some(sky.rotated([0., -1., 0., 0.])?))?;
    assert!(renderer.ray_output().is_some());
    assert_eq!(draw(&mut renderer, 11)?, [8., 0., 0., 1.]);
    renderer.set_ray_environment(None)?;
    assert!(renderer.ray_output().is_none());
    assert_eq!(draw(&mut renderer, 11)?, [0., 0., 3., 1.]);
    Ok(())
}

fn receiver_mesh(ctx: &NativeContext, slab: bool) -> Result<Mesh> {
    let mut v = vertices().to_vec();
    v.extend(vertices().map(|mut p| {
        p.position[2] = 0.5;
        p
    }));
    let idx = [0, 2, 1, 2, 0, 3, 4, 5, 6, 6, 7, 4];
    Ok(Mesh::new(ctx, &v, &idx[..if slab { 12 } else { 6 }])?)
}

fn measure(
    ctx: &NativeContext,
    d: &SamplingDevice,
    material: pbr::Material,
    lights: &GpuLights,
    slab: bool,
    samples: u32,
) -> Result<Vec<[f32; 4]>> {
    let mesh = receiver_mesh(ctx, slab)?;
    measure_mesh(ctx, d, material, lights, &mesh, samples)
}

fn measure_mesh(
    ctx: &NativeContext,
    d: &SamplingDevice,
    material: pbr::Material,
    lights: &GpuLights,
    mesh: &Mesh,
    samples: u32,
) -> Result<Vec<[f32; 4]>> {
    let (atlas, upload) = pbr::Atlas::upload(ctx, [])?;
    upload.wait()?;
    let chain = LodChain::new(mesh);
    let materials = [material];
    let objects = [pbr::Instance {
        motion_id: 1,
        material: 0,
        geometry: &chain,
        model: Mat4::from_translation(Vec3::Z * 0.25),
    }];
    let scene = pbr::Scene {
        instances: &objects,
        materials: &materials,
        atlas: &atlas,
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    let mut cache = QueryCache::new(d);
    let view = scene.queries(&mut cache, |_| QueryFlags::default())?;
    let mut hits = GpuVisibility::new(d, [16, 8])?;
    hits.set_materials(&atlas, &materials)?;
    hits.run(view, PrimaryCamera::default())?.wait()?;
    let mut tracer = GpuReferenceTracer::new(&hits)?;
    tracer
        .render(
            view,
            &hits,
            lights,
            ReferenceSettings {
                samples,
                ..Default::default()
            },
        )?
        .wait()?;
    let result = d.read_f32(tracer.output().ok_or("missing integrated frame")?)?;
    assert!(
        result
            .iter()
            .all(|p| p[3] == 1. && p[..3].iter().all(|v| v.is_finite() && *v >= 0.))
    );
    Ok(result)
}

#[test]
fn direct_point_light_crosses_off_axis_thin_sheets() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let (atlas, upload) = pbr::Atlas::upload(&ctx, [])?;
    upload.wait()?;
    let mesh = Mesh::new(&ctx, &vertices(), &[0, 2, 1, 2, 0, 3])?;
    let chain = LodChain::new(&mesh);
    let diffuse = pbr::Material {
        color: [1.; 4],
        metallic: 0.,
        specular: 0.,
        double_sided: true,
        ..Default::default()
    };
    let materials = [
        diffuse.clone(),
        pbr::Material {
            color: [1., 0.5, 0.25, 1.],
            transmission: 1.,
            ior: 1.5,
            roughness: 0.,
            ..diffuse
        },
    ];
    let panel = |motion_id, material, x, z, scale| pbr::Instance {
        motion_id,
        material,
        geometry: &chain,
        model: Mat4::from_translation(Vec3::new(x, 0., z)) * Mat4::from_scale(Vec3::splat(scale)),
    };
    // Neither pane covers the camera ray. The receiver-to-light segment
    // crosses both at the same angle, then optionally hits a solid blocker.
    let objects = [
        panel(1, 0, 0., 0.8, 1.),
        panel(2, 1, 0.1, 0.6, 0.015),
        panel(3, 1, 0.2, 0.4, 0.015),
        panel(4, 0, 0.3, 0.2, 0.015),
    ];
    let lights = GpuLights::new(
        &d,
        &[Light::new(
            LightKind::Point {
                position: [0.4, 0., 0.],
            },
            [1.; 3],
        )],
    )?;
    let sample = |count| -> Result<[f32; 4]> {
        let scene = pbr::Scene {
            instances: &objects[..count],
            materials: &materials,
            atlas: &atlas,
            msaa: Msaa::Off,
            max_error_pixels: 0.,
            max_transparent_layers: 2,
        };
        let mut cache = QueryCache::new(&d);
        let view = scene.queries(&mut cache, |_| QueryFlags::default())?;
        let mut hits = GpuVisibility::new(&d, [3, 3])?;
        hits.set_materials(&atlas, &materials)?;
        hits.run(
            view,
            PrimaryCamera {
                view_projection: Mat4::from_scale(Vec3::new(100., 100., 1.)),
                ..Default::default()
            },
        )?
        .wait()?;
        let mut tracer = GpuReferenceTracer::new(&hits)?;
        tracer
            .render(
                view,
                &hits,
                &lights,
                ReferenceSettings {
                    samples: 1,
                    max_bounces: 0,
                    ..Default::default()
                },
            )?
            .wait()?;
        Ok(d.read_f32(tracer.output().unwrap())?[4])
    };
    let bare = sample(1)?;
    assert!(bare[0] > 0.1, "{bare:?}");
    for count in 2..=4 {
        let lit = sample(count)?;
        // Fresnel at atan(1/2) for air/glass, summed over both boundaries.
        for (c, tint) in [1.0_f32, 0.5, 0.25].into_iter().enumerate() {
            let expected = if count == 4 {
                0.
            } else {
                (0.9214 * tint).powi(count as i32 - 1)
            };
            assert!(
                (lit[c] / bare[c] - expected).abs() < 0.002,
                "{count}: {lit:?} vs {bare:?}"
            );
        }
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn glass_bsdf_does_not_apply_the_radiance_jacobian_at_the_sensor() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    // With a constant unit environment, reflected and transmitted
    // energy sum to one even at a lone boundary in the Glass closure.
    let light = sky(&d, &[])?;
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let surface = pbr::Material {
        workflow: pbr::Workflow::GlassBsdf,
        metallic: 0.,
        transmission: 1.,
        roughness: 0.,
        thickness: 1.,
        ior: 1.5,
        double_sided: true,
        ..Default::default()
    };
    let img = measure_mesh(&ctx, &d, surface, &light, &mesh, 64)?;
    let mean = img.iter().map(|p| p[0]).sum::<f32>() / img.len() as f32;
    assert!((mean - 1.).abs() < 0.02, "transmission {mean}");
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn open_interfaces_refract_without_entering_the_same_volume_twice() -> Result<()> {
    let surface = pbr::Material {
        metallic: 0.,
        roughness: 0.,
        transmission: 1.,
        thickness: 1.,
        open_interface: true,
        ior: 1.333,
        double_sided: true,
        ..Default::default()
    };
    assert!(
        pbr::Material {
            attenuation_distance: 1.,
            ..surface.clone()
        }
        .validate()
        .is_err()
    );
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    // Two disconnected front faces in one mesh. They must remain distinct
    // optical interfaces without accumulating a closed medium.
    let mut points = vertices().to_vec();
    points.extend(vertices().map(|mut p| {
        p.position[2] = 0.5;
        p
    }));
    let mesh = Mesh::new(&ctx, &points, &[0, 2, 1, 2, 0, 3, 4, 6, 5, 6, 4, 7])?;
    let light = sky(&d, &[])?;
    let pixels = measure_mesh(&ctx, &d, surface, &light, &mesh, 64)?;
    // Two single interfaces apply the radiance Jacobian twice. A
    // straight-through thin sheet would produce unit radiance instead.
    let mean = pixels.iter().map(|p| p[0]).sum::<f32>() / pixels.len() as f32;
    assert!((0.25..0.45).contains(&mean), "two interfaces {mean}");
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn dry_panels_do_not_exhaust_camera_medium_queries() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let (atlas, upload) = pbr::Atlas::upload(&ctx, [])?;
    upload.wait()?;
    let mesh = Mesh::new(&ctx, &vertices(), &[0, 2, 1, 2, 0, 3])?;
    let chain = LodChain::new(&mesh);
    let materials = [
        pbr::Material::default(),
        pbr::Material {
            metallic: 0.,
            transmission: 1.,
            thickness: 1.,
            ..Default::default()
        },
    ];
    // More than the medium traversal limit of opaque panels behind the
    // eye. The glass is off axis, so every camera sample must stay valid.
    let instances: Vec<_> = (0..=140)
        .map(|i| pbr::Instance {
            motion_id: i + 1,
            material: usize::from(i == 140),
            geometry: &chain,
            model: Mat4::from_translation(if i == 140 {
                Vec3::X * 10.
            } else {
                Vec3::Z * (0.25 - i as f32)
            }),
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
    let mut hits = GpuVisibility::new(&d, [3, 3])?;
    hits.set_materials(&atlas, &materials)?;
    hits.run(view, PrimaryCamera::default())?.wait()?;
    let lights = GpuLights::new(&d, &[])?;
    let mut tracer = GpuReferenceTracer::new(&hits)?;
    tracer
        .render(view, &hits, &lights, ReferenceSettings::default())?
        .wait()?;
    let result = d.read_f32(tracer.output().unwrap())?;
    assert_eq!(result[4][3], 1.);
    Ok(())
}

#[test]
fn filtered_path_rebinds_the_queue_without_changing_radiance_or_motion() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    check_filtered_path(&ctx, &d, None, false)?;
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn fixed_base_fuses_thin_glass_and_replans_for_a_solid() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    check_filtered_path(&ctx, &d, Some(7), false)?;
    // A five-texel page cannot use the power-of-two address calculation.
    check_filtered_path(&ctx, &d, Some(2), false)?;
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn mapped_interface_replans_for_closed_media_and_mip_filters() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    check_filtered_path(&ctx, &d, Some(7), true)?;
    ctx.check_validation()?;
    Ok(())
}

const fn repeated_color_map() -> pbr::Map {
    pbr::Map {
        image: 0,
        uv: 0,
        address: [tileink::scene3d::AddressMode::Repeat; 2],
        nearest: false,
        minification: pbr::Minification::Linear,
        offset: [0.; 2],
        scale: [1.; 2],
        rotation: 0.,
    }
}

fn check_filtered_path(
    ctx: &NativeContext,
    d: &SamplingDevice,
    width: Option<u8>,
    interface: bool,
) -> Result<()> {
    let mapped = width.is_some();
    // Odd-sized image on a power-of-two page. The fixed sampler must wrap
    // the image independently of the page, including across a UV seam.
    let texels = (0..width.unwrap_or(0))
        .flat_map(|i| [i * 35, 240 - 25 * i, 20, 255])
        .collect::<Vec<_>>();
    let (atlas, upload) = if let Some(w) = width {
        pbr::Atlas::upload(ctx, [([u32::from(w), 1], texels.as_slice())])?
    } else {
        pbr::Atlas::upload(ctx, [])?
    };
    upload.wait()?;
    let quad = vertices().map(|mut v| {
        v.uv = [v.position[0], v.position[1]];
        v
    });
    let mesh = Mesh::new(ctx, &quad, &[0, 2, 1, 2, 0, 3])?;
    let chain = LodChain::new(&mesh);
    let mut hits = GpuVisibility::new(d, [43, 17])?;
    hits.enable_secondary_motion();
    let mut cache = QueryCache::new(d);
    let lights = sky(d, &[])?;
    let mut local = GpuTransport::new(&hits)?;
    // Both transports must see the same preceding camera and pose.
    // Compare the two launch preferences across changes of kernel layout.
    let mut control = GpuTransport::new(&hits)?;
    control.set_path_entry(PathEntry::RayGeneration);
    // The rear plane is only visible in reflection. Changing its medium
    // must re-plan the queue even with identical primary visibility.
    let frames: &[bool] = if interface {
        &[false, true, false, false]
    } else if width == Some(2) {
        &[false]
    } else {
        &[false, true, false]
    };
    for (frame, &glass) in frames.iter().enumerate() {
        let mut materials = [
            pbr::Material {
                metallic: 1.,
                roughness: 0.15,
                ..Default::default()
            },
            pbr::Material {
                metallic: 0.,
                double_sided: true,
                roughness: 0.4,
                thickness: if glass { 1. } else { 0. },
                transmission: if glass || mapped { 1. } else { 0. },
                ..Default::default()
            },
        ];
        if mapped {
            materials[1].maps[0] = Some(repeated_color_map());
        }
        if interface {
            // Only the reflected material changes. Reuse the same cache
            // through open -> closed -> open with mips -> open transitions.
            let rear = &mut materials[1];
            rear.open_interface = !glass;
            rear.thickness = 1.;
            rear.diffuse_transmission = 0.35;
            let mut tr = repeated_color_map();
            tr.offset = [0.125, 0.];
            if frame == 2 {
                tr.minification = pbr::Minification::LinearMipLinear;
            }
            rear.maps[pbr::Slot::Transmission as usize] = Some(tr);
        }
        let instances = [0.25, -0.25].map(|z| pbr::Instance {
            motion_id: if z > 0. { 1 } else { 2 },
            material: usize::from(z < 0.),
            geometry: &chain,
            model: Mat4::from_translation(Vec3::new(
                if z > 0. { 0. } else { frame as f32 * 0.01 },
                0.,
                z,
            )),
        });
        let scene = pbr::Scene {
            instances: &instances,
            materials: &materials,
            atlas: &atlas,
            msaa: Msaa::Off,
            max_error_pixels: 0.,
            max_transparent_layers: 1,
        };
        let view = scene.queries(&mut cache, |_| QueryFlags::default())?;
        hits.set_materials(&atlas, &materials)?;
        hits.run(view, PrimaryCamera::default())?.wait()?;
        let settings = TransportSettings {
            frame: frame as u32,
            ..Default::default()
        };
        for t in [&mut local, &mut control] {
            t.split_signals = true;
            t.rtxpt_guides = true;
            t.sampling = PathSampling::Stratified;
            t.render(view, &hits, &lights, settings)?.wait()?;
        }
        let a = local.signals(&hits).ok_or("missing local path signals")?;
        let b = control
            .signals(&hits)
            .ok_or("missing reference path signals")?;
        for (left, right) in [
            (a.radiance, b.radiance),
            (
                a.split.ok_or("missing local split lighting")?,
                b.split.ok_or("missing reference split lighting")?,
            ),
            (
                a.rtxpt.ok_or("missing local RTXPT guides")?,
                b.rtxpt.ok_or("missing reference RTXPT guides")?,
            ),
        ] {
            let actual = d.read_f32(left)?;
            let reference = d.read_f32(right)?;
            assert_eq!(actual.len(), reference.len());
            for (pixel, (x, y)) in actual.iter().zip(reference).enumerate() {
                assert_eq!(*x, y, "frame {frame}, texel {pixel}");
            }
        }
    }
    Ok(())
}

// The two facets reproduce the geometry in the grazing snapshots.
// Finite and distant rays must clear the neighboring facet and keep their
// actual segment. A disconnected blocker in the same instance still counts.
#[test]
fn path_lights_smooth_terminators_and_preserves_occluders() -> Result<()> {
    let Some((ctx, device)) = device()? else {
        return Ok(());
    };
    let (atlas, ready) = pbr::Atlas::upload(&ctx, [])?;
    ready.wait()?;
    let axis = Vec3::new(1., 0., 0.04).normalize();
    let receiver = Vec3::Z * 0.45;
    let vertex = |x, y, z, tilt| Vertex {
        position: [x, y, z],
        normal: Vec3::new(tilt, 0., 1.).normalize().to_array(),
        uv: [0.; 2],
    };
    let arc = [
        vertex(-0.9, 0., -0.09, -0.35),
        vertex(0.1, -0.6, 0.01, 0.15),
        vertex(0.1, 0.6, 0.01, 0.15),
        vertex(1.1, 0., -0.39, 0.65),
    ];
    let normal =
        (0.1 * Vec3::from_array(arc[0].normal) + 0.9 * Vec3::from_array(arc[1].normal)).normalize();
    let sun = LightKind::Directional {
        direction: (-axis).to_array(),
    };
    let point = LightKind::Point {
        position: (receiver + axis).to_array(),
    };
    let cfg = TransportSettings {
        rays: ReferenceSettings {
            samples: 1,
            max_bounces: 0,
            ..Default::default()
        },
        ..Default::default()
    };
    let camera = PrimaryCamera {
        reverse_z: true,
        ..Default::default()
    };
    let mut hits = GpuVisibility::new(&device, [17, 17])?;
    hits.enable_secondary_motion();
    let mut cache = QueryCache::new(&device);
    let mut renderer = GpuTransport::new(&hits)?;
    renderer.split_signals = true;
    renderer.rtxpt_guides = true;
    renderer.sampling = PathSampling::Stratified;
    for (smooth, wall, blocks_sun, blocks_point) in [
        (true, None, false, false),
        (false, None, true, true),
        (true, Some((0.2, 0.14)), true, true),
        (true, Some((0.92, 0.046)), false, true),
        (true, Some((1.1, 0.14)), true, false),
    ] {
        let mut points = arc.to_vec();
        if !smooth {
            for vertex in &mut points {
                vertex.normal = normal.to_array();
            }
        }
        let mut indices = vec![0, 1, 2, 1, 3, 2];
        if let Some((x, height)) = wall {
            points.extend([
                vertex(x, -0.2, -0.04, 0.),
                vertex(x, 0.2, -0.04, 0.),
                vertex(x, 0., height, 0.),
            ]);
            indices.extend([4, 5, 6]);
        }
        let mesh = Mesh::new(&ctx, &points, &indices)?;
        let chain = LodChain::new(&mesh);
        let scene = pbr::Scene {
            atlas: &atlas,
            materials: &[pbr::Material {
                color: [1.; 4],
                metallic: 0.,
                roughness: 1.,
                specular: 0.,
                ..Default::default()
            }],
            instances: &[pbr::Instance {
                geometry: &chain,
                material: 0,
                motion_id: 1,
                model: Mat4::from_translation(receiver),
            }],
            msaa: Msaa::Off,
            max_error_pixels: 0.,
            max_transparent_layers: 1,
        };
        let scene_view = scene.queries(&mut cache, |_| QueryFlags::default())?;
        hits.set_materials(&atlas, scene.materials)?;
        hits.run(scene_view, camera)?.wait()?;
        for (kind, blocked) in [(sun, blocks_sun), (point, blocks_point)] {
            let lights = GpuLights::new(&device, &[Light::new(kind, [std::f32::consts::PI; 3])])?;
            renderer.render(scene_view, &hits, &lights, cfg)?.wait()?;
            let pixel = device.read_f32(renderer.signals(&hits).unwrap().radiance)?[8 * 17 + 8][0];
            let expected = if blocked { 0. } else { normal.dot(axis) };
            assert!(
                (pixel - expected).abs() < 0.002,
                "{kind:?}, smooth {smooth}, wall {wall:?}: radiance {pixel}, expected {expected}"
            );
        }
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn filtered_path_keeps_thin_backlighting_when_the_shading_normal_is_tilted() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let texels = [255u8; 4 * 7];
    let (atlas, upload) = pbr::Atlas::upload(&ctx, [([7, 1], texels.as_slice())])?;
    upload.wait()?;
    let mut leaf = pbr::Material {
        metallic: 0.,
        double_sided: true,
        diffuse_transmission: 0.6,
        ..Default::default()
    };
    leaf.maps[0] = Some(repeated_color_map());
    let tilted = vertices().map(|v| Vertex {
        normal: [-0.8, 0., -0.6],
        ..v
    });
    // A separate patch in the same mesh blocks only the oblique light
    // arriving from +X,+Z. The receiver's own split edge must not block it.
    let blocker = tilted.map(|v| Vertex {
        position: [0.25 + v.position[0] * 0.03, v.position[1] * 0.03, 0.5],
        ..v
    });
    let mesh = Mesh::new(
        &ctx,
        &[tilted, blocker].concat(),
        &[0, 2, 1, 2, 0, 3, 4, 6, 5, 6, 4, 7],
    )?;
    let chain = LodChain::new(&mesh);
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &[leaf],
        instances: &[pbr::Instance {
            geometry: &chain,
            material: 0,
            motion_id: 1,
            model: Mat4::from_translation(Vec3::Z * 0.25),
        }],
        max_error_pixels: 0.,
        max_transparent_layers: 1,
        msaa: Msaa::Off,
    };
    let mut cache = QueryCache::new(&d);
    let view = scene.queries(&mut cache, |_| QueryFlags::default())?;
    let mut hits = GpuVisibility::new(&d, [17, 17])?;
    hits.enable_secondary_motion();
    hits.set_materials(&atlas, scene.materials)?;
    hits.run(view, PrimaryCamera::default())?.wait()?;
    let mut local = GpuTransport::new(&hits)?;
    local.sampling = PathSampling::Stratified;
    local.split_signals = true;
    local.rtxpt_guides = true;

    // Direct light is valid on both sides of a thin sheet. The two
    // grazing directions disagree on the geometric and shading sides.
    for (direction, lit) in [
        ([0., 0., -1.], true),
        ([1., 0., -0.1], false),
        ([-1., 0., 0.1], false),
        ([0., 0., 1.], true),
        ([-1., 0., -2.], false),
        ([1., 0., -2.], true),
    ] {
        let lights = GpuLights::new(&d, &[Light::lux(direction, [4.; 3])])?;
        // The environment is black. A continued path and a terminal ray must agree.
        let cfg = TransportSettings {
            rays: ReferenceSettings {
                samples: 1,
                max_bounces: 2,
                ..Default::default()
            },
            ..Default::default()
        };
        local.render(view, &hits, &lights, cfg)?.wait()?;
        let a = d.read_f32(local.signals(&hits).unwrap().radiance)?;
        let direct = TransportSettings {
            rays: ReferenceSettings {
                max_bounces: 0,
                ..cfg.rays
            },
            ..cfg
        };
        local.render(view, &hits, &lights, direct)?.wait()?;
        let b = d.read_f32(local.signals(&hits).unwrap().radiance)?;
        let center = a[8 * 17 + 8][0];
        for (x, y) in a.iter().zip(&b) {
            assert_eq!(x, y, "response mismatch for {direction:?}");
        }
        assert_eq!(center > 0., lit, "{direction:?}: {center}");
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn local_preserves_paths_on_partial_groups_and_empty_queues() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let (atlas, upload) = pbr::Atlas::upload(&ctx, [])?;
    upload.wait()?;
    let mut v = vertices().to_vec();
    v.extend(vertices().map(|mut p| {
        p.position[2] = 0.2;
        p
    }));
    let mesh = Mesh::new(&ctx, &v, &[0, 2, 1, 2, 0, 3, 4, 5, 6, 6, 7, 4])?;
    let chain = LodChain::new(&mesh);
    let materials = [pbr::Material {
        metallic: 0.,
        roughness: 0.18,
        transmission: 1.,
        thickness: 1.,
        ..Default::default()
    }];
    let instances = [pbr::Instance {
        motion_id: 1,
        material: 0,
        geometry: &chain,
        model: Mat4::from_translation(Vec3::Z * 0.25),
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
    let mut hits = GpuVisibility::new(&d, [13, 9])?;
    hits.set_materials(&atlas, &materials)?;
    hits.run(view, PrimaryCamera::default())?.wait()?;
    let lamps = sky(&d, &[])?;
    let mut t = GpuTransport::new(&hits)?;
    for invalid in [-1., f32::NAN, f32::INFINITY] {
        t.photon_radius = invalid;
        assert!(
            t.render(view, &hits, &lamps, TransportSettings::default())
                .is_err()
        );
    }
    t.photon_radius = 0.02;
    t.vertex_merging = true;
    // No area lights. No finite paths may be subtracted from the sky.
    let cfg = TransportSettings::default();
    t.render(view, &hits, &lamps, cfg)?.wait()?;
    let finite = d.read_f32(t.output().unwrap())?;
    t.vertex_merging = false;
    t.photon_radius = 0.;
    t.render(view, &hits, &lamps, cfg)?.wait()?;
    assert_eq!(finite, d.read_f32(t.output().unwrap())?);
    for (depth, samples, split) in [
        (0, 1, false),
        (6, 7, true),
        (12, 2, false),
        (4, 2, false),
        (4, 3, false),
        (2, 3, false),
    ] {
        let cfg = TransportSettings {
            rays: ReferenceSettings {
                samples,
                max_bounces: depth,
                ..Default::default()
            },
            ..Default::default()
        };
        t.split_signals = split;
        t.rtxpt_guides = split;
        t.sampling = if depth == 2 {
            PathSampling::BlueNoise
        } else {
            PathSampling::Adaptive
        };
        t.caustic_splitting = depth == 4;
        t.caustic_branches = 4;
        t.path_guiding = depth == 4;
        // This environment has no finite photon source. The grid must
        // remain empty and the original sampling PDF must survive intact.
        t.photon_radius = if depth == 2 { 0.025 } else { 0. };
        let mut render = || -> Result<Vec<[f32; 4]>> {
            t.capture_chunks(true);
            t.render(view, &hits, &lamps, cfg)?.wait()?;
            let chunks = t.drain_chunks().collect::<Vec<_>>();
            assert_eq!(chunks.len(), 0, "depth {depth} samples {samples}");
            for chunk in chunks {
                chunk.wait()?;
            }
            let mut values = d.read_f32(t.output().unwrap())?;
            assert!(values.iter().all(|p| p[3] == 1.));
            if split {
                let signals = t.signals(&hits).unwrap();
                values.extend(d.read_f32(signals.split.unwrap())?);
                values.extend(d.read_f32(signals.rtxpt.unwrap())?);
            }
            Ok(values)
        };
        let a = render()?;
        // The second pass must start with empty queues and fresh per-path state.
        let b = render()?;
        for (x, y) in a.iter().flatten().zip(b.iter().flatten()) {
            assert!(
                (x - y).abs() < 0.0002 * (1. + x.abs()),
                "{depth} {x} vs {y}"
            );
        }
    }
    // An odd sample count crosses a Local submission boundary in offline mode.
    let mut offline = GpuReferenceTracer::new(&hits)?;
    let rays = ReferenceSettings {
        samples: 17,
        ..Default::default()
    };
    offline.render(view, &hits, &lamps, rays)?.wait()?;
    let expected = d.read_f32(offline.output().unwrap())?;
    offline.render(view, &hits, &lamps, rays)?.wait()?;
    assert_eq!(d.read_f32(offline.output().unwrap())?, expected);
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn smooth_reflections_move_independently_of_the_receiver() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let (atlas, upload) = pbr::Atlas::upload(&ctx, [])?;
    upload.wait()?;
    let mesh = Mesh::new(&ctx, &vertices(), &[0, 2, 1, 2, 0, 3])?;
    let chain = LodChain::new(&mesh);
    let lights = GpuLights::new(&d, &[])?;
    // The receiver at +0.25 is stationary. The target behind the eye at
    // -0.25 moves right by 0.3 pixels in the orthographic film.
    for (metallic, reflected) in [(1., true), (0., false)] {
        let materials = [
            pbr::Material {
                metallic,
                specular: 1.,
                roughness: 0.01,
                ..Default::default()
            },
            pbr::Material {
                double_sided: true,
                ..Default::default()
            },
        ];
        let mut cache = QueryCache::new(&d);
        let mut hits = GpuVisibility::new(&d, [3, 3])?;
        hits.set_materials(&atlas, &materials)?;
        hits.enable_secondary_motion();
        let mut transport = GpuTransport::new(&hits)?;
        transport.rtxpt_guides = true;
        for x in [0., 0.2] {
            let instances = [Vec3::Z * 0.25, Vec3::new(x, 0., -0.25)];
            let instances = std::array::from_fn::<_, 2, _>(|i| pbr::Instance {
                motion_id: i as u64 + 1,
                material: i,
                geometry: &chain,
                model: Mat4::from_translation(instances[i]),
            });
            let scene = pbr::Scene {
                instances: &instances,
                materials: &materials,
                atlas: &atlas,
                msaa: Msaa::Off,
                max_error_pixels: 0.,
                max_transparent_layers: 1,
            };
            let view = scene.queries(&mut cache, |_| QueryFlags::default())?;
            hits.run(view, PrimaryCamera::default())?.wait()?;
            transport
                .render(view, &hits, &lights, TransportSettings::default())?
                .wait()?;
            let signals = transport.signals(&hits).unwrap();
            assert!(signals.split.is_none());
            let guides = d.read_f32(signals.rtxpt.unwrap())?;
            assert_eq!(guides.len(), 4 * 9);
            let [dx, dy, ..] = guides[3 * 9 + 4];
            if x != 0. {
                let receiver_motion = d.read_f32(hits.hits())?[2 * 9 + 4];
                assert!(receiver_motion[0].abs() < 0.002 && receiver_motion[1].abs() < 0.002);
            }
            if reflected && x != 0. {
                assert!((dx + 0.3).abs() < 0.002 && dy.abs() < 0.002, "{dx}, {dy}");
            } else {
                assert!(dx.abs() < 0.002 && dy.abs() < 0.002, "{dx}, {dy}");
            }
        }
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn rtxpt_stratifies_one_glass_path_per_camera_sample() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let (atlas, upload) = pbr::Atlas::upload(&ctx, [])?;
    upload.wait()?;
    let mesh = Mesh::new(&ctx, &vertices(), &[0, 2, 1, 2, 0, 3])?;
    let chain = LodChain::new(&mesh);
    // A reflected red object requires an actual continuation. In contrast,
    // the guide has already integrated a perfect reflection into a red sky
    // (bistro-curtain.md). That exact term survives even at 1 SPP.
    for (ior, roughness, direct_sky) in [
        (1.5_f32, 0., false),
        (1.5, 0.02, false),
        (3., 0., false),
        (1.5, 0., true),
        (3., 0., true),
        (1.5, 0.02, true),
    ] {
        let materials = [
            pbr::Material {
                color: [1.; 4],
                metallic: 0.,
                roughness,
                transmission: 1.,
                ior,
                thickness: 0.,
                ..Default::default()
            },
            pbr::Material {
                color: [0., 1., 0., 1.],
                workflow: pbr::Workflow::Unlit,
                ..Default::default()
            },
            pbr::Material {
                color: [1., 0., 0., 1.],
                workflow: pbr::Workflow::Unlit,
                double_sided: true,
                ..Default::default()
            },
        ];
        let instances = [0, 1, 2].map(|i| pbr::Instance {
            motion_id: i + 1,
            material: i as usize,
            geometry: &chain,
            model: Mat4::from_translation(Vec3::Z * [0.25, 0.5, -0.25][i as usize]),
        });
        let scene = pbr::Scene {
            instances: &instances[..if direct_sky { 2 } else { 3 }],
            materials: &materials,
            atlas: &atlas,
            msaa: Msaa::Off,
            max_error_pixels: 0.,
            max_transparent_layers: 1,
        };
        let mut cache = QueryCache::new(&d);
        let view = scene.queries(&mut cache, |_| QueryFlags::default())?;
        let mut hits = GpuVisibility::new(&d, [3, 3])?;
        hits.set_materials(&atlas, &materials)?;
        hits.enable_secondary_motion();
        hits.run(view, PrimaryCamera::default())?.wait()?;
        let mut lights = GpuLights::new(&d, &[])?;
        lights.set_environment(Some(GpuEnvironment::from_latlong(
            &d,
            [1, 1],
            &[[1., 0., 0.]],
        )?))?;
        let mut transport = GpuTransport::new(&hits)?;
        transport.rtxpt_guides = true;
        // Thin sheet at normal incidence, F = 2 F0 / (1 + F0).
        let f0 = ((ior - 1.) / (ior + 1.)).powi(2);
        let f = 2. * f0 / (1. + f0);
        // With equal proposal probabilities each selected event
        // carries twice its physical Fresnel weight.
        let mut options = TransportSettings::default();
        transport.render(view, &hits, &lights, options)?.wait()?;
        let one = d.read_f32(transport.output().unwrap())?[4];
        // A non-delta BSDF also samples direct sky at the first hit,
        // even when its only continuation goes to the green receiver.
        let direct_only = if roughness == 0. {
            one[0] == 0.
        } else {
            (0. ..0.001).contains(&one[0])
        };
        if direct_sky && roughness == 0. {
            assert!(
                (one[0] - f).abs() < 0.002
                    && (one[1] - (1. - f)).abs() < 0.002
                    && one[2] == 0.
                    && one[3] == 1.,
                "exact sky with one transmitted continuation {ior}: {one:?}"
            );
        } else {
            assert!(
                ((one[0] - 2. * f).abs() < 0.002 && one[1] == 0.
                    || direct_only && (one[1] - 2. * (1. - f)).abs() < 0.002)
                    && one[2] == 0.
                    && one[3] == 1.,
                "roughness {roughness}, single path: {one:?}"
            );
        }
        options.rays.samples = 4;
        transport.render(view, &hits, &lights, options)?.wait()?;
        let four = d.read_f32(transport.output().unwrap())?[4];
        // Four draws use two strata per lobe or reuse the known sky.
        // Their mean recovers the physical reflected/transmitted energy.
        assert!(
            (four[0] - f).abs() < 0.002
                && (four[1] - (1. - f)).abs() < 0.002
                && four[2] == 0.
                && four[3] == 1.,
            "roughness {roughness}, four paths: {four:?}"
        );
    }
    Ok(())
}

#[test]
fn repeated_bc7_mips_keep_the_short_axis_after_it_reaches_one_texel() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let format = pbr::BlockFormat::Bc7;
    if !format.supported(&ctx) {
        return Ok(());
    }
    // Constant BC7 mode 6 blocks. Only the final level is green. The
    // preceding levels end in partial blocks and keep shrinking in X.
    let levels = (0..6)
        .map(|level| {
            let channel = if level == 5 { 21 } else { 7 };
            let block = 64u128 | (0x3fff << channel) | (0xffff << 49);
            let w = (63usize >> level).div_ceil(4);
            let h = (5usize >> level).max(1).div_ceil(4);
            block.to_le_bytes().repeat(w * h)
        })
        .collect::<Vec<_>>();
    let (atlas, upload) = pbr::Atlas::upload_images(
        &ctx,
        &[pbr::AtlasImage::Blocks {
            size: [63, 5],
            format,
            levels: &levels,
        }],
    )?;
    upload.wait()?;
    let mesh = Mesh::new(
        &ctx,
        &vertices().map(|mut v| {
            v.uv = [v.position[0] * 64., v.position[1]];
            v
        }),
        &[0, 2, 1, 2, 0, 3],
    )?;
    check_green_repeated_map(&ctx, &d, &atlas, &mesh, pbr::Minification::LinearMipNearest)
}

#[test]
fn repeated_rgba_linear_reads_beyond_first_atlas_row() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    // The last quarter is green and lies past the 16384-texel page pitch.
    // The header holds mip origins, so only the directory has this pitch.
    let mut texels = [255, 0, 0, 255].repeat(256 * 96);
    texels.extend([0, 255, 0, 255].repeat(256 * 32));
    let (atlas, upload) = pbr::Atlas::upload(&ctx, [([256, 128], texels.as_slice())])?;
    upload.wait()?;
    let mesh = Mesh::new(
        &ctx,
        &vertices().map(|mut v| {
            v.uv = [0.5, -0.125];
            v
        }),
        &[0, 2, 1, 2, 0, 3],
    )?;
    check_green_repeated_map(&ctx, &d, &atlas, &mesh, pbr::Minification::Linear)
}

fn check_green_repeated_map(
    ctx: &NativeContext,
    d: &SamplingDevice,
    atlas: &pbr::Atlas,
    mesh: &Mesh,
    minification: pbr::Minification,
) -> Result<()> {
    let chain = LodChain::new(mesh);
    let mut material = pbr::Material {
        color: [1.; 4],
        workflow: pbr::Workflow::Unlit,
        ..Default::default()
    };
    material.maps[pbr::Slot::Base as usize] = Some(pbr::Map {
        minification,
        ..repeated_color_map()
    });
    // Exercise the fixed directory, not the base-only sampler.
    material.maps[pbr::Slot::Surface as usize] = material.maps[pbr::Slot::Base as usize];
    let scene = pbr::Scene {
        instances: &[pbr::Instance {
            motion_id: 1,
            material: 0,
            geometry: &chain,
            model: Mat4::from_translation(Vec3::Z * 0.5),
        }],
        materials: &[material],
        atlas,
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    let mut cache = QueryCache::new(d);
    let view = scene.queries(&mut cache, |_| QueryFlags::default())?;
    let mut hits = GpuVisibility::new(d, [9, 7])?;
    hits.set_materials(atlas, scene.materials)?;
    hits.enable_secondary_motion();
    hits.run(view, PrimaryCamera::default())?.wait()?;
    let lights = sky(d, &[Light::lux([0., 0., 1.], [1.; 3])])?;
    let mut path = GpuTransport::new(&hits)?;
    path.rtxpt_guides = true;
    path.sampling = PathSampling::Stratified;
    path.render(view, &hits, &lights, TransportSettings::default())?
        .wait()?;
    let pixel = d.read_f32(path.output().unwrap())?[3 * 9 + 4];
    assert!(pixel[1] > 0.99 && pixel[0] < 0.01, "{pixel:?}");
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn camera_guide_queue_matches_compute_on_partial_tiles() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    // A patterned receiver behind two closed interfaces. The first two
    // hits must agree on ownership of the queued third hit, even when a
    // hardware wave spans several 40x40 screen regions.
    let texels = [255, 32, 0, 255, 32, 240, 0, 255, 128, 64, 255, 255];
    let (atlas, upload) = pbr::Atlas::upload(&ctx, [([3, 1], texels.as_slice())])?;
    upload.wait()?;
    let quad = vertices().map(|mut v| {
        v.uv = [v.position[0] + 0.37 * v.position[1], v.position[1]];
        v
    });
    let mesh = Mesh::new(&ctx, &quad, &[0, 2, 1, 2, 0, 3])?;
    let chain = LodChain::new(&mesh);
    let mut glass = pbr::Material {
        color: [1.; 4],
        metallic: 0.,
        roughness: 0.,
        transmission: 1.,
        ior: 1.,
        thickness: 0.01,
        ..Default::default()
    };
    glass.maps[pbr::Slot::Surface as usize] = Some(repeated_color_map());
    let mut target = pbr::Material {
        color: [1.; 4],
        workflow: pbr::Workflow::Unlit,
        ..Default::default()
    };
    target.maps[pbr::Slot::Base as usize] = Some(repeated_color_map());
    let materials = [glass, target];
    let instances = [0, 1, 2].map(|i| pbr::Instance {
        motion_id: i + 1,
        material: usize::from(i == 2),
        geometry: &chain,
        model: Mat4::from_translation(Vec3::Z * (0.25 + i as f32 * 0.25)),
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
    let mut hits = GpuVisibility::new(&d, [83, 47])?;
    hits.set_materials(&atlas, &materials)?;
    hits.enable_secondary_motion();
    hits.run(view, PrimaryCamera::default())?.wait()?;
    let lights = sky(&d, &[Light::lux([0., 0., 1.], [1.; 3])])?;
    let run = |entry, frame, seed| -> Result<_> {
        let mut t = GpuTransport::new(&hits)?;
        t.rtxpt_guides = true;
        t.sampling = PathSampling::Stratified;
        if let Some(request) = entry {
            t.set_path_entry(request);
        }
        let mut options = TransportSettings::default();
        options.rays.max_bounces = 4;
        options.frame = frame;
        options.rays.seed = seed;
        t.render(view, &hits, &lights, options)?.wait()?;
        Ok((t.active_entry(), d.read_f32(t.output().unwrap())?))
    };
    // The hit queue precomputes the Sobol pair and per-bounce keys.
    // Frame zero alone would mask a missing second coordinate.
    for (frame, seed) in [(0, 42), (0x8123_4567, 0xfedc_ba98)] {
        let (entry, expected) = run(Some(PathEntry::Compute), frame, seed)?;
        assert_eq!(entry, Some(PathEntry::Compute));
        assert!(expected.iter().any(|p| (p[0] - expected[0][0]).abs() > 0.1));
        let (automatic, actual) = run(None, frame, seed)?;
        let (preferred, _) = run(Some(PathEntry::RayGeneration), frame, seed)?;
        assert_eq!(automatic, preferred);
        if std::env::var_os("TILEINK_REQUIRE_RAY_GENERATION").is_some() {
            assert_eq!(automatic, Some(PathEntry::RayGeneration));
        }
        for (i, (a, b)) in actual.iter().zip(&expected).enumerate() {
            for c in 0..4 {
                assert!((a[c] - b[c]).abs() < 0.0001, "pixel {i}: {a:?} vs {b:?}");
            }
        }
    }
    Ok(())
}

#[test]
fn specular_guide_tracks_transmitted_geometry_even_without_illumination() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let (atlas, upload) = pbr::Atlas::upload(&ctx, [])?;
    upload.wait()?;
    let mesh = Mesh::new(&ctx, &vertices(), &[0, 2, 1, 2, 0, 3])?;
    let chain = LodChain::new(&mesh);
    let materials = [
        pbr::Material {
            metallic: 0.,
            roughness: 0.01,
            transmission: 1.,
            thickness: 0.,
            ..Default::default()
        },
        pbr::Material::default(),
    ];
    // The two smooth panes should select the opaque receiver behind them.
    let instances = [0, 1, 2].map(|i| pbr::Instance {
        motion_id: i + 1,
        material: usize::from(i == 2),
        geometry: &chain,
        model: Mat4::from_translation(Vec3::Z * (0.25 + i as f32 * 0.25)),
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
    let mut hits = GpuVisibility::new(&d, [3, 3])?;
    hits.set_materials(&atlas, &materials)?;
    hits.enable_secondary_motion();
    hits.run(view, PrimaryCamera::default())?.wait()?;
    let lights = GpuLights::new(&d, &[])?;
    let mut transport = GpuTransport::new(&hits)?;
    transport.rtxpt_guides = true;
    transport
        .render(view, &hits, &lights, TransportSettings::default())?
        .wait()?;
    let previous = d.read_f32(transport.signals(&hits).unwrap().rtxpt.unwrap())?;
    assert!(
        (previous[9 + 4][3] - 0.25).abs() < 0.002,
        "{:?}",
        previous[9 + 4]
    );
    // A pan behind thin glass follows the background, not the pane.
    hits.run(
        view,
        PrimaryCamera {
            view_projection: Mat4::from_translation(Vec3::X * 0.2),
            ..Default::default()
        },
    )?
    .wait()?;
    transport
        .render(view, &hits, &lights, TransportSettings::default())?
        .wait()?;
    let guides = d.read_f32(transport.signals(&hits).unwrap().rtxpt.unwrap())?;
    let motion = guides[27 + 4];
    assert!(
        (motion[0] + 0.3).abs() < 0.002 && motion[1].abs() < 0.002,
        "{motion:?}"
    );
    hits.run(
        view,
        PrimaryCamera {
            generation: 2,
            ..Default::default()
        },
    )?
    .wait()?;
    transport
        .render(view, &hits, &lights, TransportSettings::default())?
        .wait()?;
    let guides = d.read_f32(transport.signals(&hits).unwrap().rtxpt.unwrap())?;
    assert_eq!(guides[27 + 4][..2], [0., 0.]);
    // The same cut must also invalidate the proposal and variance buffers.
    transport.path_guiding = true;
    transport.sampling = PathSampling::Adaptive;
    let cfg = TransportSettings {
        rays: ReferenceSettings {
            samples: 4,
            ..Default::default()
        },
        ..Default::default()
    };
    for (cut, age) in [(3, 1.), (3, 2.), (3, 3.), (3, 4.), (4, 1.)] {
        hits.run(
            view,
            PrimaryCamera {
                generation: cut,
                ..Default::default()
            },
        )?
        .wait()?;
        transport.render(view, &hits, &lights, cfg)?.wait()?;
        let stats = d.read_f32(transport.allocation_history().unwrap())?;
        assert!(stats.iter().all(|p| p[3] >= 1.));
        assert!(stats.iter().all(|p| p.iter().all(|x| x.is_finite())));
        let paths = stats.iter().map(|p| p[3]).sum::<f32>();
        if age < 4. {
            assert_eq!(stats[5][3], 4.);
            assert_eq!(paths, 36.);
        } else {
            assert!(paths < 36., "converged dark pixels should release work");
        }
        assert_eq!(stats[4][2], age, "variance history for generation {cut}");
    }
    transport.sampling = PathSampling::Stratified;
    transport.render(view, &hits, &lights, cfg)?.wait()?;
    assert!(transport.allocation_history().is_none());
    transport.sampling = PathSampling::Adaptive;
    transport.adaptive_target_error = 0.;
    transport.render(view, &hits, &lights, cfg)?.wait()?;
    assert!(transport.allocation_history().is_none());
    transport.adaptive_target_error = GpuTransport::DEFAULT_ADAPTIVE_TARGET_ERROR;
    let mut two = cfg;
    two.rays.samples = 2;
    transport.render(view, &hits, &lights, two)?.wait()?;
    assert!(transport.allocation_history().is_none());
    for invalid in [-0.01, f32::NAN, f32::INFINITY] {
        transport.adaptive_target_error = invalid;
        assert!(transport.render(view, &hits, &lights, cfg).is_err());
    }
    Ok(())
}

#[test]
fn split_signals_preserve_direct_energy_across_chunks() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let (atlas, upload) = pbr::Atlas::upload(&ctx, [])?;
    upload.wait()?;
    let mesh = Mesh::new(&ctx, &vertices(), &[0, 2, 1, 2, 0, 3])?;
    let chain = LodChain::new(&mesh);
    let materials = [pbr::Material {
        metallic: 0.,
        specular: 0.,
        color: [0.25, 0.5, 1., 1.],
        ..Default::default()
    }];
    let objects = [pbr::Instance {
        motion_id: 1,
        material: 0,
        geometry: &chain,
        model: Mat4::from_translation(Vec3::Z * 0.25),
    }];
    let scene = pbr::Scene {
        instances: &objects,
        materials: &materials,
        atlas: &atlas,
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    let mut cache = QueryCache::new(&d);
    let view = scene.queries(&mut cache, |_| QueryFlags::default())?;
    let mut hits = GpuVisibility::new(&d, [13, 9])?;
    hits.set_materials(&atlas, &materials)?;
    let lights = GpuLights::new(&d, &[Light::lux([0., 0., 1.], [std::f32::consts::PI; 3])])?;
    let mut tracer = GpuTransport::new(&hits)?;
    tracer.split_signals = true;
    tracer.caustic_splitting = true;
    for (i, (sampling, samples)) in [
        (PathSampling::Stratified, 5),
        (PathSampling::Adaptive, 3),
        (PathSampling::Stratified, 1),
        (PathSampling::Adaptive, 16),
        (PathSampling::Adaptive, 67),
    ]
    .into_iter()
    .enumerate()
    {
        hits.run(view, PrimaryCamera::default())?.wait()?;
        assert!(tracer.signals(&hits).is_none());
        tracer.sampling = sampling;
        tracer
            .render(
                view,
                &hits,
                &lights,
                TransportSettings {
                    frame: i as u32,
                    rays: ReferenceSettings {
                        samples,
                        max_bounces: if samples == 1 { 0 } else { 2 },
                        ..Default::default()
                    },
                    ..Default::default()
                },
            )?
            .wait()?;
        let s = tracer.signals(&hits).ok_or("missing guide")?;
        let color = d.read_f32(s.radiance)?;
        let split = d.read_f32(s.split.ok_or("missing lobes")?)?;
        assert_eq!(split.len(), color.len() * 6);
        for (p, c) in color.iter().enumerate() {
            assert_eq!(c[3], 1.);
            for ch in 0..3 {
                let v = split[p][ch] + split[p + color.len()][ch] + split[p + 5 * color.len()][ch];
                assert!(
                    (v - c[ch]).abs() < 1e-5 && (c[ch] - materials[0].color[ch]).abs() < 1e-4,
                    "{sampling:?} {p} {c:?}"
                );
            }
        }
    }
    tracer.sampling = PathSampling::Stratified;
    tracer.caustic_splitting = false;
    tracer.set_cache(RadianceCache::Orca {
        seed_percent: 0.,
        voxel_size: 0.1,
    });
    assert!(
        tracer
            .render(view, &hits, &lights, TransportSettings::default())
            .is_err()
    );
    assert!(tracer.signals(&hits).is_none());
    Ok(())
}

#[test]
fn matched_indices_do_not_create_a_multiple_scattering_highlight() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let lamps = GpuLights::new(&d, &[Light::lux([0., 0., 1.], [1.; 3])])?;
    let m = pbr::Material {
        metallic: 0.,
        roughness: 1.,
        ior: 1.,
        color: [0., 0., 0., 1.],
        ..Default::default()
    };
    let img = measure(&ctx, &d, m, &lamps, false, 1)?;
    assert!(img.iter().all(|v| v[0] == 0.));
    Ok(())
}

#[test]
fn oblique_dielectric_uses_the_incident_microfacet_angle() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let lamps = GpuLights::new(
        &d,
        &[Light::new(
            LightKind::Directional {
                direction: [0.96, 0., 0.28],
            },
            [1.; 3],
        )],
    )?;
    let surface = pbr::Material {
        metallic: 0.,
        roughness: 0.6,
        color: [0., 0., 0., 1.],
        ..Default::default()
    };
    let p = measure(&ctx, &d, surface, &lamps, false, 1)?[0];
    // cos(theta_h)=sqrt((1+0.28)/2)=0.8, relative index 1/1.5.
    let t = 0.84_f64.sqrt();
    let f = f64::midpoint(
        ((0.8 - 1.5 * t) / (0.8 + 1.5 * t)).powi(2),
        ((1.2 - t) / (1.2 + t)).powi(2),
    );
    let a2 = 0.6_f64.powi(4);
    let ndf = a2 / (std::f64::consts::PI * (1. + (a2 - 1.) * 0.64).powi(2));
    let smith = 0.56 / (0.28 + (a2 + (1. - a2) * 0.28_f64.powi(2)).sqrt());
    let single = f * ndf * smith / 4.;
    // Independent 128-point Gauss-Legendre quadrature of the separable
    // Smith kernel gives E(1), E(0.28) and 2 integral E(u) u du.
    let avg = 0.797_129_022_3;
    let f_avg = 0.04 + 0.96 / 21.;
    let multi = 0.28 / std::f64::consts::PI * (1. - 0.824_526_704_5) * (1. - 0.781_539_483_5)
        / (1. - avg)
        * f_avg
        * f_avg
        * avg
        / (1. - f_avg * (1. - avg));
    assert!(
        (f64::from(p[0]) - single - multi).abs() < 0.000_002,
        "{p:?} vs {}",
        single + multi
    );
    Ok(())
}

fn sky(d: &SamplingDevice, lights: &[Light]) -> Result<GpuLights> {
    let mut l = GpuLights::new(d, lights)?;
    l.set_environment(Some(GpuEnvironment::from_latlong(d, [1, 1], &[[1.; 3]])?))?;
    Ok(l)
}

#[test]
fn concentrated_environment_mis_integrates_a_bright_polar_cap() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mut lights = GpuLights::new(&d, &[])?;
    // Rotate north onto the diffuse normal. The normalized projected area
    // of a polar cap of angular radius theta is sin(theta)^2.
    let q = glam::Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2);
    for (height, peak) in [(8, 48.), (32, 1024.)] {
        let mut sky = vec![[1.; 3]; height];
        sky[0] = [peak; 3];
        let env = GpuEnvironment::from_latlong(&d, [1, height as u32], &sky)?;
        lights.set_environment(Some(env.rotated(q.to_array())?))?;
        let pixels = measure(
            &ctx,
            &d,
            pbr::Material {
                metallic: 0.,
                specular: 0.,
                ..Default::default()
            },
            &lights,
            false,
            256,
        )?;
        let mean = pixels.iter().map(|p| p[0]).sum::<f32>() / pixels.len() as f32;
        let expected = 1. + (peak - 1.) * (std::f32::consts::PI / height as f32).sin().powi(2);
        assert!((mean / expected - 1.).abs() < 0.025, "{mean} vs {expected}");
    }
    Ok(())
}

#[test]
fn rotated_environment_mis_integrates_the_visible_hemisphere() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    // The diffuse normal faces -Z. The upper and lower sky hemispheres
    // have unequal flux, so an unrotated BSDF lookup or PDF changes the mean.
    let env = GpuEnvironment::from_latlong(&d, [1, 2], &[[8., 0., 0.], [0., 1., 0.]])?;
    let mut lights = GpuLights::new(&d, &[])?;
    for (sign, channel, value) in [(-1., 0, 8.), (1., 1, 1.)] {
        let q = glam::Quat::from_rotation_x(sign * std::f32::consts::FRAC_PI_2);
        lights.set_environment(Some(env.rotated(q.to_array())?))?;
        let mat = pbr::Material {
            metallic: 0.,
            specular: 0.,
            ..Default::default()
        };
        let pixels = measure(&ctx, &d, mat, &lights, false, 128)?;
        let mean = pixels.iter().map(|p| p[channel]).sum::<f32>() / pixels.len() as f32;
        assert!((mean / value - 1.).abs() < 0.03, "{mean}");
        assert!(pixels.iter().all(|p| p[1 - channel] < 1e-4));
    }
    Ok(())
}

#[test]
fn bvh_mis_preserves_diffuse_sky_with_occluded_lights() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    // A non-power-of-two tree containing bright lights behind the surface
    // must still recover the white environment, including the BSDF branch.
    let lamps = sky(
        &d,
        &[Light::new(
            LightKind::Point {
                position: [0., 0., 1.],
            },
            [10.; 3],
        ); 6],
    )?;
    let mat = pbr::Material {
        metallic: 0.,
        specular: 0.,
        ..Default::default()
    };
    let pixels = measure(&ctx, &d, mat, &lamps, false, 64)?;
    let mean = pixels.iter().map(|p| p[0]).sum::<f32>() / pixels.len() as f32;
    assert!((mean - 1.).abs() < 0.03, "joint MIS {mean}");
    Ok(())
}

#[test]
fn an_ideal_mirror_sees_the_sky_independently_of_light_selection() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let lamps = sky(
        &d,
        &[Light::new(
            LightKind::Point {
                position: [1., 1., -1.],
            },
            [100.; 3],
        ); 8],
    )?;
    let pixels = measure(
        &ctx,
        &d,
        pbr::Material {
            roughness: 0.,
            ..Default::default()
        },
        &lamps,
        false,
        1,
    )?;
    for p in pixels {
        assert!((p[0] - 1.).abs() < 0.0001, "{p:?}");
    }
    Ok(())
}

#[test]
fn polished_solid_is_passive_under_uniform_illumination() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let glass = pbr::Material {
        roughness: 0.015,
        metallic: 0.,
        transmission: 1.,
        thickness: 1.,
        ior: 1.5,
        ..Default::default()
    };
    let pixels = measure(&ctx, &d, glass, &sky(&d, &[])?, true, 64)?;
    let mean = pixels.iter().map(|p| p[0]).sum::<f32>() / pixels.len() as f32;
    assert!(mean > 0.75 && mean < 1.05, "glass energy {mean}");
    Ok(())
}

#[test]
fn unmatched_exit_inside_a_slab_preserves_the_surrounding_medium() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let (atlas, upload) = pbr::Atlas::upload(&ctx, [])?;
    upload.wait()?;
    let glass = pbr::Material {
        roughness: 0.,
        metallic: 0.,
        transmission: 1.,
        thickness: 1.,
        ior: 1.,
        double_sided: true,
        ..Default::default()
    };
    // The second mesh has a back face inside the first slab, but no
    // preceding entry on this ray. Its exit must not pop the glass.
    let materials = [
        pbr::Material {
            attenuation_distance: 1.,
            attenuation_color: [0.25, 0.0625, 1.],
            ..glass.clone()
        },
        glass,
    ];
    let mut v = vertices().to_vec();
    v.extend(vertices().map(|mut p| {
        p.position[2] = 0.5;
        p
    }));
    let outer = Mesh::new(&ctx, &v, &[0, 2, 1, 2, 0, 3, 4, 5, 6, 6, 7, 4])?;
    let inner = Mesh::new(&ctx, &vertices(), &[0, 1, 2, 2, 3, 0])?;
    let chains = [LodChain::new(&outer), LodChain::new(&inner)];
    let instances = [0, 1].map(|i| pbr::Instance {
        motion_id: i as u64 + 1,
        material: i,
        geometry: &chains[i],
        model: Mat4::from_translation(Vec3::Z * [0.25, 0.5][i]),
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
    let mut hits = GpuVisibility::new(&d, [16, 8])?;
    hits.set_materials(&atlas, &materials)?;
    hits.run(view, PrimaryCamera::default())?.wait()?;
    let mut tracer = GpuReferenceTracer::new(&hits)?;
    tracer
        .render(
            view,
            &hits,
            &sky(&d, &[])?,
            ReferenceSettings {
                samples: 4,
                max_bounces: 4,
                ..Default::default()
            },
        )?
        .wait()?;
    for p in d.read_f32(tracer.output().ok_or("missing integrated frame")?)? {
        assert_eq!(p[3], 1., "dropped a path at an unmatched exit: {p:?}");
        for (actual, expected) in p[..3].iter().zip([0.5, 0.25, 1.]) {
            assert!((actual - expected).abs() < 1e-4, "{p:?}");
        }
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn overlapping_shells_in_one_instance_absorb_over_the_union() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let glass = pbr::Material {
        roughness: 0.,
        metallic: 0.,
        transmission: 1.,
        thickness: 1.,
        ior: 1.,
        attenuation_distance: 1.,
        attenuation_color: [0.25, 0.0625, 1.],
        ..Default::default()
    };
    // Two slabs of the same medium, [0, 0.375] and [0.125, 0.5].
    // The first back face must leave the second slab active.
    let mut points = Vec::new();
    for z in [0., 0.375, 0.125, 0.5] {
        points.extend(vertices().map(|mut p| {
            p.position[2] = z;
            p
        }));
    }
    let slab = [0, 2, 1, 2, 0, 3, 4, 5, 6, 6, 7, 4];
    let indices = [slab, slab.map(|i| i + 8)].concat();
    let mesh = Mesh::new(&ctx, &points, &indices)?;
    for p in measure_mesh(&ctx, &d, glass, &sky(&d, &[])?, &mesh, 4)? {
        assert!(
            (p[0] - 0.5).abs() < 1e-4 && (p[1] - 0.25).abs() < 1e-4,
            "{p:?}"
        );
        assert!((p[2] - 1.).abs() < 1e-4, "{p:?}");
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn absorption_scales_with_world_distance_inside_a_slab() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let glass = pbr::Material {
        roughness: 0.,
        metallic: 0.,
        transmission: 1.,
        thickness: 1.,
        ior: 1.,
        attenuation_distance: 1.,
        attenuation_color: [0.25, 0.0625, 1.],
        ..Default::default()
    };
    let pixels = measure(&ctx, &d, glass, &sky(&d, &[])?, true, 4)?;
    for p in pixels {
        assert!(
            (p[0] - 0.5).abs() < 0.0001
                && (p[1] - 0.25).abs() < 0.0001
                && (p[2] - 1.).abs() < 0.0001,
            "{p:?}"
        );
    }
    Ok(())
}

#[test]
fn free_flight_extinction_matches_analytic_slab_and_scattering_returns_light() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mut glass = pbr::Material {
        roughness: 0.,
        metallic: 0.,
        transmission: 1.,
        thickness: 1.,
        ior: 1.,
        scatter_distance: 0.5,
        scatter_color: [0.; 3],
        ..Default::default()
    };
    let lamps = sky(&d, &[])?;
    let first = measure(&ctx, &d, glass.clone(), &lamps, true, 256)?;
    let mean = |p: &[[f32; 4]], c: usize| p.iter().map(|x| x[c]).sum::<f32>() / (p.len() as f32);
    assert!((mean(&first, 0) - (-1_f32).exp()).abs() < 0.015);
    glass.scatter_color = [0.9, 0.3, 0.];
    let next = measure(&ctx, &d, glass, &lamps, true, 256)?;
    assert!(mean(&next, 0) > mean(&next, 1) && mean(&next, 1) > mean(&next, 2));
    assert!((mean(&next, 2) - mean(&first, 0)).abs() < 1e-5);
    Ok(())
}

#[test]
fn transport_reselects_profiles_and_media_without_recreating_the_tracer() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let (atlas, job) = pbr::Atlas::upload(&ctx, [])?;
    job.wait()?;
    let mesh = receiver_mesh(&ctx, true)?;
    let chain = LodChain::new(&mesh);
    let matte = pbr::Material {
        metallic: 0.,
        specular: 0.,
        ..Default::default()
    };
    let scene = pbr::Scene {
        instances: &[pbr::Instance {
            motion_id: 1,
            material: 0,
            geometry: &chain,
            model: Mat4::from_translation(Vec3::Z * 0.25),
        }],
        materials: std::slice::from_ref(&matte),
        atlas: &atlas,
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    let mut cache = QueryCache::new(&d);
    let view = scene.queries(&mut cache, |_| QueryFlags::default())?;
    let mut hits = GpuVisibility::new(&d, [9, 7])?;
    let mut tracer = GpuReferenceTracer::new(&hits)?;
    let mut render = |m: &pbr::Material, lights: &GpuLights| -> Result<_> {
        hits.set_materials(&atlas, std::slice::from_ref(m))?;
        hits.run(view, PrimaryCamera::default())?.wait()?;
        tracer
            .render(
                view,
                &hits,
                lights,
                ReferenceSettings {
                    samples: 1,
                    ..Default::default()
                },
            )?
            .wait()?;
        assert_eq!(tracer.active_entry(), Some(PathEntry::Compute));
        Ok(d.read_f32(tracer.output().unwrap())?)
    };
    // No change to emitter kind, count, material or binding layout.
    let mut lights = GpuLights::new(
        &d,
        &[Light::new(
            LightKind::Point {
                position: [0., 0., -0.75],
            },
            [1.; 3],
        )],
    )?;
    let plain = render(&matte, &lights)?;
    let profile = IesProfile::parse(
        "IESNA:LM-63-2002\nTILT=NONE\n1 -1 1 3 1 1 2 0 0 0 1 1 1\n0 90 180 0 100 100 200",
        [0., 0., 1.],
        [1., 0., 0.],
    )?;
    lights.set_ies(0, Some(profile))?;
    let profiled = render(&matte, &lights)?;
    assert!(
        plain
            .iter()
            .zip(&profiled)
            .all(|(a, b)| a[0] > 0. && (b[0] * 2. - a[0]).abs() < 1e-6)
    );
    lights.set_ies(0, None)?;
    assert_eq!(render(&matte, &lights)?, plain);

    // Only the material row changes. The entry and exit are half a metre apart.
    let sky = sky(&d, &[])?;
    let mut glass = pbr::Material {
        metallic: 0.,
        roughness: 0.,
        transmission: 1.,
        ior: 1.,
        attenuation_distance: 1.,
        attenuation_color: [0.25, 1., 1.],
        ..Default::default()
    };
    let thin = render(&glass, &sky)?;
    glass.thickness = 1.;
    let solid = render(&glass, &sky)?;
    assert!(
        thin.iter()
            .zip(&solid)
            .all(|(a, b)| (a[0] - 1.).abs() < 1e-5
                && (b[0] - 0.5).abs() < 1e-5
                && (b[1] - 1.).abs() < 1e-5)
    );
    glass.thickness = 0.;
    assert_eq!(render(&glass, &sky)?, thin);
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn ies_scales_the_connection_and_hdr_preserves_values_above_white() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mut lights = GpuLights::new(
        &d,
        &[Light::new(
            LightKind::Point {
                position: [0., 0., -0.75],
            },
            [1.; 3],
        )],
    )?;
    let m = pbr::Material {
        metallic: 0.,
        specular: 0.,
        ..Default::default()
    };
    let a = measure(&ctx, &d, m.clone(), &lights, false, 1)?;
    let profile = IesProfile::parse(
        "IESNA:LM-63-2002\nTILT=NONE\n1 -1 1 3 1 1 2 0 0 0 1 1 1\n0 90 180 0 100 100 200",
        [0., 0., 1.],
        [1., 0., 0.],
    )?;
    lights.set_ies(0, Some(profile))?;
    let b = measure(&ctx, &d, m, &lights, false, 1)?;
    for (a, b) in a.iter().zip(b) {
        assert!(a[0] > 0. && (b[0] * 2. - a[0]).abs() < 1e-6);
    }
    assert!(GpuEnvironment::from_hdr(&d, b"bad").is_err());
    let hdr = GpuEnvironment::from_hdr(
        &d,
        b"#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n-Y 1 +X 1\n\x80\x40\x20\x83",
    )?;
    let mut sky = GpuLights::new(&d, &[])?;
    sky.set_environment(Some(hdr))?;
    let rgb = measure(
        &ctx,
        &d,
        pbr::Material {
            roughness: 0.,
            ..Default::default()
        },
        &sky,
        false,
        1,
    )?;
    assert_eq!(rgb[0], [4., 2., 1., 1.]);
    Ok(())
}
