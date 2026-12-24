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
    let lights = GpuLights::new(&d, &sources)?;
    let mut path = GpuTransport::new(&hits)?;
    path.sampling = PathSampling::Stratified;
    path.schedule = PathSchedule::Local;
    let mut render = |enabled, frame, generation, expected| -> Result<_> {
        hits.run(
            view,
            PrimaryCamera {
                generation,
                ..Default::default()
            },
        )?
        .wait()?;
        path.nee_at = enabled;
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
    let base = render(true, 3, 0, 0)?;
    for i in 0..3 {
        render(true, i, 1, i)?;
    }
    let learned = render(true, 3, 1, 3)?;
    assert_ne!(learned, base, "feedback never reached the path shader");
    assert_eq!(render(true, 3, 2, 0)?, base, "cut retained stale feedback");
    for channel in 0..2 {
        let avg = |a: &[[f32; 4]]| a.iter().map(|v| v[channel]).sum::<f32>() / a.len() as f32;
        let expected = avg(&base);
        let actual = avg(&learned);
        assert!(
            expected > 0.1 && (actual - expected).abs() < 0.08 * expected,
            "channel {channel}: {actual} vs {expected}"
        );
    }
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
    let mut render = |offset: f32, enabled: bool| -> Result<_> {
        let mut light = pbr::Material {
            emissive: [1.; 3],
            emissive_strength: 10.,
            double_sided: true,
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
                    nee_at: enabled,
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
    let red = render(0., false)?;
    let green = render(0.5, true)?;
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
