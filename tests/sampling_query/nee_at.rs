//! Direct-light proposals are independent of the denoiser and of path reuse.
use super::*;
use tileink::scene3d::{AddressMode, Msaa, Renderer3D, View, pbr};

#[test]
fn nee_at_reprojects_feedback_and_resets_on_cuts() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let (atlas, job) = pbr::Atlas::upload(&ctx, [])?;
    job.wait()?;
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let materials = [pbr::Material {
        metallic: 0.,
        specular: 0.,
        color: [1.; 4],
        ..Default::default()
    }];
    let scene = pbr::Scene {
        instances: &[pbr::Instance {
            geometry: &chain,
            model: Mat4::from_translation(0.5 * Vec3::Z),
            motion_id: 1,
            material: 0,
        }],
        materials: &materials,
        atlas: &atlas,
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    let mut cache = QueryCache::new(&d);
    let view = scene.queries(&mut cache, |_| QueryFlags::default())?;
    let mut hits = GpuVisibility::new(&d, [99, 77])?;
    hits.set_materials(&atlas, &materials)?;
    let pi = std::f32::consts::PI;
    // A partial second light page exercises the scan and inverse lookup.
    // Both colors have equal irradiance despite the 1024:1 source count.
    let mut sources = vec![Light::lux([0., 0., 1.], [pi / 1024., 0., 0.]); 1024];
    sources.push(Light::lux([0., 0., 1.], [0., pi, 0.]));
    let mut lights = GpuLights::new(&d, &sources)?;
    let mut path = GpuTransport::new(&hits)?;
    path.sampling = PathSampling::Stratified;
    path.schedule = PathSchedule::Local;
    let mut render = |sources: &[Light], frame, generation, expected| -> Result<_> {
        lights.update(sources)?;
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
        assert_eq!(path.nee_at_history_index(), Some(expected));
        Ok(d.read_f32(path.output().ok_or("missing direct light")?)?)
    };
    let base = render(&sources, 3, 0, 0)?;
    for i in 0..3 {
        render(&sources, i, 1, i)?;
    }
    let learned = render(&sources, 3, 1, 3)?;
    assert_ne!(learned, base, "feedback never reached the path shader");
    assert_eq!(
        render(&sources, 3, 2, 0)?,
        base,
        "cut retained stale feedback"
    );
    for channel in 0..2 {
        let avg = |a: &[[f32; 4]]| a.iter().map(|v| v[channel]).sum::<f32>() / a.len() as f32;
        let expected = avg(&base);
        let actual = avg(&learned);
        assert!(
            expected > 0.1 && (actual - expected).abs() < 0.08 * expected,
            "channel {channel}: {actual} vs {expected}"
        );
    }
    // Slot-preserving changes keep the proposal table, never old radiance.
    sources[1024] = Light::lux([0., 0., 1.], [0., 0., pi]);
    let changed = render(&sources, 4, 2, 1)?;
    assert!(changed.iter().all(|c| c[1] == 0.));
    assert!(changed.iter().any(|c| c[2] > 0.1));
    sources.pop();
    render(&sources, 5, 2, 0)?;
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn nee_at_textured_emitter_lights_an_off_axis_receiver() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let (atlas, job) = pbr::Atlas::upload(&ctx, [([2, 1], &[255, 0, 0, 255, 0, 128, 0, 255][..])])?;
    job.wait()?;
    let mut verts = vertices();
    for v in &mut verts {
        v.uv = [0.25, 0.5];
    }
    let mesh = Mesh::new(&ctx, &verts, QUAD)?;
    let geometry = LodChain::new(&mesh);
    let instances = [
        pbr::Instance {
            geometry: &geometry,
            material: 0,
            motion_id: 1,
            model: Mat4::IDENTITY,
        },
        pbr::Instance {
            geometry: &geometry,
            material: 1,
            motion_id: 2,
            model: Mat4::from_translation(Vec3::new(2.5, 0., 1.5))
                * Mat4::from_scale(Vec3::splat(0.1)),
        },
    ];
    let size = [35, 33];
    let target = ctx.create_texture(size[0], size[1])?;
    let mut renderer = Renderer3D::new(&ctx);
    let mut render = |offset: f32, samples: u32, front_emission_only: bool| -> Result<_> {
        let mut light = pbr::Material {
            emissive: [1.; 3],
            emissive_strength: 10.,
            double_sided: true,
            front_emission_only,
            ..Default::default()
        };
        light.maps[pbr::Slot::Emissive as usize] = Some(pbr::Map {
            image: 0,
            uv: 0,
            address: [AddressMode::Repeat; 2],
            nearest: true,
            minification: pbr::Minification::default(),
            offset: [offset, 0.],
            scale: [1.; 2],
            rotation: 0.,
        });
        let materials = [
            pbr::Material {
                metallic: 0.,
                specular: 0.,
                color: [1.; 4],
                ..Default::default()
            },
            light,
        ];
        let scene = pbr::Scene {
            instances: &instances,
            materials: &materials,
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
                    schedule: PathSchedule::Local,
                    samples,
                    bounces: 0,
                    environment: [0.; 3],
                    ..Default::default()
                },
                &[],
            )?
            .wait()?;
        let image = d.read_f32(renderer.ray_transport_output().unwrap())?;
        let mut sum = [0.; 3];
        for rgb in image {
            for i in 0..3 {
                sum[i] += rgb[i];
            }
        }
        Ok(sum)
    };
    let red = render(0., 4, false)?;
    // The receiver sees only the back of the panel. Changing the
    // hemisphere must invalidate previous samples even with the same UVs.
    assert_eq!(render(0., 4, true)?, [0.; 3]);
    let green = render(0.5, 4, false)?;
    assert!(red[0] > 1. && red[1] == 0. && red[2] == 0., "{red:?}");
    assert!(
        green[1] > 1. && green[0] == 0. && green[2] == 0.,
        "{green:?}"
    );
    // Green is half intensity in sRGB and around 22 percent in linear light.
    assert!(
        (0.17..0.27).contains(&(green[1] / red[0])),
        "{red:?}, {green:?}"
    );
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn nee_at_tessellation_and_relighting_preserve_energy() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let (atlas, job) = pbr::Atlas::upload(&ctx, [])?;
    job.wait()?;
    let wall = Mesh::new(&ctx, &vertices(), QUAD)?;
    let wall = LodChain::new(&wall);
    // A dense off-axis panel, with a non-power-of-two final run.
    let mut verts = Vec::new();
    let mut indices = Vec::new();
    for y in 0..9 {
        for x in 0..9 {
            let first = verts.len() as u32;
            for [u, v] in [[0, 0], [1, 0], [1, 1], [0, 1]] {
                verts.push(Vertex {
                    position: [(x + u) as f32 / 9. - 0.5, (y + v) as f32 / 9. - 0.5, 0.],
                    normal: [0., 0., 1.],
                    uv: [0.; 2],
                });
            }
            indices.extend(QUAD.iter().map(|i| first + i));
        }
    }
    let panel = Mesh::new(&ctx, &verts, &indices)?;
    let panel = LodChain::new(&panel);
    let materials = [
        pbr::Material {
            metallic: 0.,
            specular: 0.,
            color: [1.; 4],
            ..Default::default()
        },
        pbr::Material {
            emissive: [1., 0., 0.],
            emissive_strength: 16.,
            double_sided: true,
            ..Default::default()
        },
    ];
    let scene = pbr::Scene {
        instances: &[
            pbr::Instance {
                geometry: &wall,
                material: 0,
                motion_id: 1,
                model: Mat4::IDENTITY,
            },
            pbr::Instance {
                geometry: &panel,
                material: 1,
                motion_id: 2,
                model: Mat4::from_translation(Vec3::new(2., 0., 1.5)),
            },
        ],
        materials: &materials,
        atlas: &atlas,
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    let size = [97, 81];
    let target = ctx.create_texture(size[0], size[1])?;
    let mut renderer = Renderer3D::new(&ctx);
    let mut render = |samples, emission, age| -> Result<_> {
        scene
            .render_rays(
                &mut renderer,
                &target,
                size,
                View::default(),
                pbr::RaySettings {
                    schedule: PathSchedule::Local,
                    samples,
                    bounces: 1,
                    environment: [0.; 3],
                    ..Default::default()
                },
                &[Light::lux([0., 0., -1.], emission)],
            )?
            .wait()?;
        assert_eq!(renderer.nee_at_history_index(), age);
        let pixels = d.read_f32(renderer.ray_transport_output().unwrap())?;
        let mut sum = [0_f32; 3];
        for c in pixels {
            for k in 0..3 {
                sum[k] += c[k];
            }
        }
        Ok(sum)
    };
    let green = [0., 1., 0.];
    let base = render(4, green, Some(0))?;
    assert!(base[0] > 1. && base[1] > 1., "{base:?}");
    let first = render(1, green, Some(0))?;
    let prior = render(1, green, Some(1))?;
    let blue = render(1, [0., 0., 1.], Some(2))?;
    assert_eq!(blue[1], 0.);
    for c in [first, prior, blue] {
        assert!(
            (c[0] / base[0] - 1.).abs() < 0.10,
            "panel {c:?} vs {base:?}"
        );
        assert!(
            ((c[1] + c[2]) / base[1] - 1.).abs() < 0.10,
            "sun {c:?} vs {base:?}"
        );
    }
    ctx.check_validation()?;
    Ok(())
}
