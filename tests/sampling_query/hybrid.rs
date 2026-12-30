//! Tiny off-screen light-transport tests. No timing or interactive windows.
use super::*;
use tileink::scene3d::{Msaa, SuperResolution as Sr, View, hybrid::*, pbr};

fn direct_only() -> Settings {
    Settings {
        indirect: Cascades {
            levels: 0,
            ..Default::default()
        },
        shadows: Denoiser::Off,
        specular: Denoiser::Off,
        diffuse: Denoiser::Off,
        anti_aliasing: AntiAliasing::Off,
        reflections: None,
        occlusion: Occlusion {
            radius: 0.,
            contact: 0.,
            ..Default::default()
        },
        ..Default::default()
    }
}
fn capture(target: &NativeTexture, size: [u32; 2], name: &str) -> Result<()> {
    let Some(root) = std::env::var_os("TILEINK_HYBRID_CAPTURE") else {
        return Ok(());
    };
    let path = std::path::PathBuf::from(root);
    std::fs::create_dir_all(&path)?;
    let file = std::fs::File::create(path.join(format!("{name}.png")))?;
    let image = target.readback()?.readback()?;
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), size[0], size[1]);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut out = encoder.write_header()?;
    out.write_image_data(bytemuck::cast_slice(&image.pixels))?;
    Ok(())
}
fn matte() -> pbr::Material {
    pbr::Material {
        color: [1.; 4],
        metallic: 0.,
        roughness: 0.8,
        specular: 0.,
        double_sided: true,
        ..Default::default()
    }
}
const fn sun() -> Light {
    Light::new(
        LightKind::Directional {
            direction: [0., 0., -1.],
        },
        [std::f32::consts::PI; 3],
    )
}
fn modes(device: &SamplingDevice) -> Vec<Intersection> {
    let mut v = vec![Intersection::Software];
    if device.supports_ray_queries() {
        v.push(Intersection::Hardware);
    }
    v
}

/// A small raised plate covers the solar disk and leaves the sky open.
/// The same baked panorama must still serve the far field and ideal mirrors.
#[test]
fn hybrid_daylight_keeps_sky_in_solar_shadow() -> Result<()> {
    use tileink::scene3d::sampling::scene::Daylight;

    let ctx = graphics::context()?;
    let dev = SamplingDevice::new(&ctx);
    let (atlas, ready) = pbr::Atlas::upload(&ctx, [])?;
    ready.wait()?;
    let mesh = Mesh::with_software_queries(&ctx, &vertices(), QUAD, None)?;
    let chain = LodChain::new(&mesh);
    let materials = [
        matte(),
        pbr::Material {
            color: [0., 0., 0., 1.],
            ray_visibility: pbr::RayVisibility::Secondary,
            ..matte()
        },
        pbr::Material {
            roughness: 0.,
            metallic: 1.,
            ..matte()
        },
    ];
    let receiver = |material| pbr::Instance {
        geometry: &chain,
        material,
        motion_id: 1,
        model: Mat4::IDENTITY,
    };
    let blocker = pbr::Instance {
        geometry: &chain,
        material: 1,
        motion_id: 2,
        model: Mat4::from_translation(Vec3::Z * 1.8) * Mat4::from_scale(Vec3::splat(0.1)),
    };
    let open = [receiver(0)];
    let shade = [receiver(0), blocker];
    let mirror = [receiver(2)];
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &materials,
        instances: &open,
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    let sky = Daylight::default()
        .bake(&dev)?
        .rotated(glam::Quat::from_rotation_x(std::f32::consts::FRAC_PI_2).to_array())?;
    let target = ctx.create_texture(97, 65)?;
    let view = View {
        vertical_fov: 0.08,
        ..View::default()
    };
    let average =
        |pixels: &[[f32; 4]]| pixels.iter().map(|p| p[1]).sum::<f32>() / pixels.len() as f32;
    for intersection in modes(&dev) {
        let mut renderer = Renderer::new(&ctx);
        renderer.set_environment(Some(sky.clone()))?;
        let mut render =
            |instances: &[pbr::Instance<'_>], view, cfg, lamps: &[Light]| -> Result<_> {
                renderer
                    .render(
                        &pbr::Scene { instances, ..scene },
                        &target,
                        view,
                        cfg,
                        lamps,
                    )?
                    .wait()?;
                Ok(dev.read_f32(renderer.linear().unwrap())?)
            };
        let mut cfg = Settings {
            intersection,
            view: ViewMode::Direct,
            direct: Direct {
                history: 0,
                neighbors: 0,
                ..Default::default()
            },
            ..direct_only()
        };
        let mut fill = Light::new(
            LightKind::Point {
                position: [1., 0.8, 2.],
            },
            [40., 38., 41.],
        );
        fill.radius = 0.32;
        for lamps in [&[][..], &[fill][..]] {
            cfg.direct.key = KeyLight::None;
            let combined = average(&render(&open, view, cfg, lamps)?);
            cfg.direct.key = KeyLight::FirstDirectional;
            let separate = average(&render(&open, view, cfg, lamps)?);
            assert!(
                combined > 1. && (separate / combined - 1.).abs() < 0.04,
                "{intersection:?} daylight irradiance: combined {combined}, separate {separate}"
            );
        }

        let dark = render(&shade, view, cfg, &[])?;
        let sky_hits = dark.iter().filter(|p| p[1] > 0.01).count();
        assert!(
            20 * sky_hits >= 17 * dark.len(),
            "{intersection:?} {sky_hits}/{} shadow samples still receive sky",
            dark.len()
        );
        cfg.view = ViewMode::KeyVisibility;
        let shadow = render(&shade, view, cfg, &[])?;
        assert!(
            shadow.iter().all(|p| p[0] == 0.),
            "{intersection:?} solar disc visibility"
        );

        // An explicit key still takes priority over the environment key.
        let manual = Light::new(
            LightKind::Directional {
                direction: [-0.6, 0., -1.],
            },
            [1.; 3],
        );
        let other = render(&shade, view, cfg, &[manual])?;
        assert!(
            other.iter().all(|p| p[0] == 1.),
            "{intersection:?} explicit key visibility"
        );

        // Exact reflected directions retain the complete sun and sky.
        cfg = Settings {
            view: ViewMode::Reflections,
            reflections: Some(Reflections {
                screen_steps: 0,
                ..Default::default()
            }),
            ..cfg
        };
        let complete = render(&mirror, view, cfg, &[])?;
        cfg.direct.key = KeyLight::None;
        let control = render(&mirror, view, cfg, &[])?;
        assert!(complete.iter().any(|p| p[1] > 1000.));
        assert_eq!(complete, control, "{intersection:?} daylight reflection");

        let sunward = View {
            camera: Mat4::from_rotation_y(std::f32::consts::PI),
            ..view
        };
        cfg.view = ViewMode::Beauty;
        let combined = render(&[], sunward, cfg, &[])?;
        cfg.direct.key = KeyLight::FirstDirectional;
        let separate = render(&[], sunward, cfg, &[])?;
        assert!(combined.iter().any(|p| p[1] > 1000.));
        assert_eq!(combined, separate, "{intersection:?} daylight background");
    }
    ctx.check_validation()?;
    Ok(())
}

/// A small delta set is exact even when the sky is sampled. Above the
/// budget it can share the reservoir without changing the expected energy.
#[test]
fn hybrid_delta_lights_keep_exact_illumination_with_sampled_sky() -> Result<()> {
    let ctx = graphics::context()?;
    let device = SamplingDevice::new(&ctx);
    let (atlas, ready) = pbr::Atlas::upload(&ctx, [])?;
    ready.wait()?;
    let mesh = Mesh::with_software_queries(&ctx, &vertices(), QUAD, None)?;
    let chain = LodChain::new(&mesh);
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &[matte()],
        instances: &[pbr::Instance {
            geometry: &chain,
            motion_id: 1,
            material: 0,
            model: Mat4::IDENTITY,
        }],
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    let target = ctx.create_texture(33, 33)?;
    let pi = std::f32::consts::PI;
    let lights = [
        Light::new(
            LightKind::Point {
                position: [0., 0., 1.],
            },
            [pi, 0., 0.],
        ),
        Light::new(
            LightKind::Point {
                position: [0., 0., 2.],
            },
            [0., pi, 0.],
        ),
    ];
    for intersection in modes(&device) {
        let mut renderer = Renderer::new(&ctx);
        let cfg = Settings {
            intersection,
            direct: Direct {
                candidates: 4,
                history: 0,
                neighbors: 0,
                key: KeyLight::None,
                ..Default::default()
            },
            ..direct_only()
        };
        let mut draw = |cfg: Settings, lights: &[Light]| -> Result<_> {
            renderer
                .render(&scene, &target, View::default(), cfg, lights)?
                .wait()?;
            let pixels = device.read_f32(renderer.linear().unwrap())?;
            let isolated = lights.len() <= cfg.direct.candidates as usize;
            if isolated && lights.len() == 2 {
                let center = pixels[16 * 33 + 16];
                assert!(
                    (center[0] - 1.).abs() < 0.001,
                    "{intersection:?}: {center:?}"
                );
                assert!(
                    (center[1] - 0.25).abs() < 0.001,
                    "{intersection:?}: {center:?}"
                );
            }
            let mut sum = [0.; 3];
            for pixel in pixels {
                if !isolated {
                    assert!(pixel[..3].iter().filter(|v| **v > 1.0e-6).count() <= 1);
                }
                for (c, value) in sum.iter_mut().zip(pixel) {
                    *c += f64::from(value);
                }
            }
            Ok(sum.map(|v| v / (33. * 33.)))
        };
        let sky = Settings {
            environment: [0., 0., 0.5],
            ..cfg
        };
        let expected = [
            draw(cfg, &lights[..1])?[0],
            draw(cfg, &lights[1..])?[1],
            draw(sky, &[])?[2],
        ];
        for candidates in [1, 4] {
            let mut actual = [0.; 3];
            for seed in 1..=16 {
                let direct = Direct {
                    candidates,
                    ..sky.direct
                };
                let frame = draw(
                    Settings {
                        seed,
                        direct,
                        ..sky
                    },
                    &lights,
                )?;
                for (v, f) in actual.iter_mut().zip(frame) {
                    *v += f / 16.;
                }
            }
            for (actual, expected) in actual.into_iter().zip(expected) {
                assert!(
                    (actual - expected).abs() < expected * 0.065,
                    "{intersection:?} ({candidates}): {actual} vs {expected}"
                );
            }
        }
    }
    ctx.check_validation()?;
    Ok(())
}

/// The front-facing smooth patch bends toward a grazing light even when
/// the triangle plane is facing away. An unrelated wall still occludes it.
/// A constant tilted vertex normal does not justify bending a flat plane.
#[test]
fn hybrid_visibility_follows_convex_smooth_normals_at_the_terminator() -> Result<()> {
    let ctx = graphics::context()?;
    let device = SamplingDevice::new(&ctx);
    let (atlas, ready) = pbr::Atlas::upload(&ctx, [])?;
    ready.wait()?;
    let target = ctx.create_texture(17, 17)?;
    let patch = |curved: bool| {
        vertices().map(|mut v| {
            v.position = (Vec3::from_array(v.position) * 0.25).to_array();
            let slope = if curved { 0.4 * v.position[0] } else { 0. };
            v.normal = Vec3::new(0.24 + slope, 0., 1.).normalize().to_array();
            v
        })
    };
    let curved = Mesh::with_software_queries(&ctx, &patch(true), QUAD, None)?;
    let flat = Mesh::with_software_queries(&ctx, &patch(false), QUAD, None)?;
    let blocker = Mesh::with_software_queries(&ctx, &vertices(), QUAD, None)?;
    let wall = Mat4::from_translation(Vec3::X * 0.55)
        * Mat4::from_rotation_y(std::f32::consts::FRAC_PI_2)
        * Mat4::from_scale(Vec3::splat(0.1));
    let direction = Vec3::new(-1., 0., 0.06).normalize().to_array();
    let light = Light::new(
        LightKind::Directional { direction },
        [std::f32::consts::PI; 3],
    );
    let expected = -Vec3::from_array(direction).dot(
        (Vec3::from_array(patch(true)[0].normal) + Vec3::from_array(patch(true)[2].normal))
            .normalize(),
    );
    for intersection in modes(&device) {
        let mut renderer = Renderer::new(&ctx);
        for key in [KeyLight::None, KeyLight::FirstDirectional] {
            let mut sample = |mesh: &Mesh, blocked: bool| -> Result<f32> {
                let receiver = LodChain::new(mesh);
                let obstacle = LodChain::new(&blocker);
                let objects = [
                    pbr::Instance {
                        geometry: &receiver,
                        motion_id: 1,
                        material: 0,
                        model: Mat4::IDENTITY,
                    },
                    pbr::Instance {
                        geometry: &obstacle,
                        motion_id: 2,
                        material: 0,
                        model: wall,
                    },
                ];
                let scene = pbr::Scene {
                    atlas: &atlas,
                    materials: &[matte()],
                    instances: &objects[..=usize::from(blocked)],
                    msaa: Msaa::Off,
                    max_error_pixels: 0.,
                    max_transparent_layers: 1,
                };
                let cfg = Settings {
                    intersection,
                    environment: [0.; 3],
                    direct: Direct {
                        key,
                        angular_radius: 0.,
                        history: 0,
                        neighbors: 0,
                        ..Default::default()
                    },
                    ..direct_only()
                };
                renderer
                    .render(&scene, &target, View::default(), cfg, &[light])?
                    .wait()?;
                Ok(device.read_f32(renderer.linear().unwrap())?[8 * 17 + 8][0])
            };
            let clear = sample(&curved, false)?;
            let hidden = sample(&curved, true)?;
            let planar = sample(&flat, false)?;
            assert!(
                (clear - expected).abs() < 0.002 && hidden < 1e-6 && planar < 1e-6,
                "{intersection:?} {key:?} clear {clear}, expected {expected}, blocked {hidden}, flat {planar}"
            );
        }
    }
    ctx.check_validation()?;
    Ok(())
}

/// Grazing rays sent from the center of the left facet enter the next
/// facet of this convex arc. Smooth shading sees the light. A separate
/// blocker in the same mesh must still shadow it, up to the light endpoint.
#[test]
fn hybrid_terminator_clears_the_adjacent_facet_only() -> Result<()> {
    let ctx = graphics::context()?;
    let device = SamplingDevice::new(&ctx);
    let (atlas, ready) = pbr::Atlas::upload(&ctx, [])?;
    ready.wait()?;
    let target = ctx.create_texture(17, 17)?;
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
    // The center ray hits (0, 0, 0) with weights (0.1, 0.45, 0.45).
    let normal =
        (0.1 * Vec3::from_array(arc[0].normal) + 0.9 * Vec3::from_array(arc[1].normal)).normalize();
    let axis = Vec3::new(1., 0., 0.04).normalize();
    let directional = LightKind::Directional {
        direction: (-axis).to_array(),
    };
    let local = LightKind::Point {
        position: axis.to_array(),
    };
    let mut renderer = Renderer::new(&ctx);
    // The short wall below the distant ray intercepts the segment
    // aimed back at the point. The last wall is beyond that point.
    for (wall, blocks_sun, blocks_point) in [
        (None, false, false),
        (Some((0.2, 0.14)), true, true),
        (Some((0.92, 0.046)), false, true),
        (Some((1.1, 0.14)), true, false),
    ] {
        let mut points = arc.to_vec();
        let mut faces = vec![0, 1, 2, 1, 3, 2];
        if let Some((x, height)) = wall {
            points.extend([
                vertex(x, -0.2, -0.04, 0.),
                vertex(x, 0.2, -0.04, 0.),
                vertex(x, 0., height, 0.),
            ]);
            faces.extend([4, 5, 6]);
        }
        let mesh = Mesh::with_software_queries(&ctx, &points, &faces, None)?;
        let chain = LodChain::new(&mesh);
        let scene = pbr::Scene {
            atlas: &atlas,
            materials: &[matte()],
            instances: &[pbr::Instance {
                geometry: &chain,
                motion_id: 1,
                material: 0,
                model: Mat4::IDENTITY,
            }],
            msaa: Msaa::Off,
            max_error_pixels: 0.,
            max_transparent_layers: 1,
        };
        for intersection in modes(&device) {
            for (key, kind) in [
                (KeyLight::FirstDirectional, directional),
                (KeyLight::None, directional),
                (KeyLight::None, local),
            ] {
                let light = Light::new(kind, [std::f32::consts::PI; 3]);
                let mut settings = direct_only();
                settings.intersection = intersection;
                settings.environment = [0.; 3];
                settings.direct.key = key;
                settings.direct.angular_radius = 0.;
                renderer
                    .render(&scene, &target, View::default(), settings, &[light])?
                    .wait()?;
                let value = device.read_f32(renderer.linear().unwrap())?[8 * 17 + 8][0];
                let blocked = if matches!(kind, LightKind::Directional { .. }) {
                    blocks_sun
                } else {
                    blocks_point
                };
                let expected = if blocked { 0. } else { normal.dot(axis) };
                assert!(
                    (value - expected).abs() < 0.002,
                    "{intersection:?} {key:?} {kind:?} wall {wall:?}: got {value}, expected {expected}"
                );
            }
        }
    }
    ctx.check_validation()?;
    Ok(())
}

/// A point source has no projected area in a perfect mirror. In
/// particular, the minimum width of a GGX lobe must not create one.
#[test]
fn hybrid_delta_mirror_does_not_widen_a_point_light() -> Result<()> {
    let ctx = graphics::context()?;
    let device = SamplingDevice::new(&ctx);
    let (atlas, ready) = pbr::Atlas::upload(&ctx, [])?;
    ready.wait()?;
    let mesh = Mesh::with_software_queries(&ctx, &vertices(), QUAD, None)?;
    let chain = LodChain::new(&mesh);
    let target = ctx.create_texture(33, 33)?;
    let light = Light::new(
        LightKind::Point {
            position: [0., 0., 1.],
        },
        [1.; 3],
    );
    for intersection in modes(&device) {
        let mut renderer = Renderer::new(&ctx);
        let mut radiance = |metallic: f32, roughness: f32| -> Result<f32> {
            let scene = pbr::Scene {
                atlas: &atlas,
                materials: &[pbr::Material {
                    metallic,
                    roughness,
                    ..matte()
                }],
                instances: &[pbr::Instance {
                    geometry: &chain,
                    motion_id: 1,
                    material: 0,
                    model: Mat4::IDENTITY,
                }],
                msaa: Msaa::Off,
                max_error_pixels: 0.,
                max_transparent_layers: 1,
            };
            let cfg = Settings {
                intersection,
                environment: [0.; 3],
                ..direct_only()
            };
            renderer
                .render(&scene, &target, View::default(), cfg, &[light])?
                .wait()?;
            Ok(device.read_f32(renderer.linear().unwrap())?[16 * 33 + 16][0])
        };
        let mirror = radiance(1., 0.)?;
        let glossy = radiance(1., 0.35)?;
        let diffuse = radiance(0., 0.)?;
        assert!(
            mirror < 1e-6 && glossy > 0.1 && diffuse > 0.1,
            "{intersection:?}: mirror {mirror}, glossy {glossy}, diffuse {diffuse}"
        );
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn hybrid_thin_diffuse_tint_filters_only_the_transmitted_lobe() -> Result<()> {
    let ctx = graphics::context()?;
    let device = SamplingDevice::new(&ctx);
    let (atlas, ready) = pbr::Atlas::upload(&ctx, [])?;
    ready.wait()?;
    let mesh = Mesh::with_software_queries(&ctx, &vertices(), QUAD, None)?;
    let chain = LodChain::new(&mesh);
    // One row uses the tagged record. Beyond ten row bits the renderer
    // switches to the full surface layout.
    for count in [1, 1025] {
        let materials = vec![
            pbr::Material {
                color: [0.6, 0.4, 0.8, 1.],
                diffuse_color: [0., 1., 0.25],
                diffuse_transmission: 0.5,
                ..matte()
            };
            count
        ];
        let scene = pbr::Scene {
            atlas: &atlas,
            materials: &materials,
            instances: &[pbr::Instance {
                geometry: &chain,
                motion_id: 1,
                material: 0,
                model: Mat4::IDENTITY,
            }],
            msaa: Msaa::Off,
            max_error_pixels: 0.,
            max_transparent_layers: 1,
        };
        let target = ctx.create_texture(33, 33)?;
        for intersection in modes(&device) {
            let mut renderer = Renderer::new(&ctx);
            let cfg = Settings {
                intersection,
                environment: [0.; 3],
                ..direct_only()
            };
            for (z, expected) in [(-1., [0.3, 0.2, 0.4]), (1., [0., 0.2, 0.1])] {
                let key = Light::new(
                    LightKind::Directional {
                        direction: [0., 0., z],
                    },
                    [std::f32::consts::PI; 3],
                );
                renderer
                    .render(&scene, &target, View::default(), cfg, &[key])?
                    .wait()?;
                let rgb = device.read_f32(renderer.linear().unwrap())?[16 * 33 + 16];
                for (actual, want) in rgb[..3].iter().zip(expected) {
                    assert!(
                        (actual - want).abs() < 0.002,
                        "{intersection:?} z={z}: {rgb:?}"
                    );
                }
            }
        }
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn hybrid_metal_fraction_blends_responses_once() -> Result<()> {
    let ctx = graphics::context()?;
    let device = SamplingDevice::new(&ctx);
    let (atlas, ready) = pbr::Atlas::upload(&ctx, [])?;
    ready.wait()?;
    let mesh = Mesh::with_software_queries(&ctx, &vertices(), QUAD, None)?;
    let chain = LodChain::new(&mesh);
    let target = ctx.create_texture(17, 17)?;
    for intersection in modes(&device) {
        let mut renderer = Renderer::new(&ctx);
        for thin_glass in [false, true] {
            let mut center = |metallic| -> Result<_> {
                let scene = pbr::Scene {
                    atlas: &atlas,
                    materials: &[pbr::Material {
                        color: [0.85, 0.4, 0.15, 1.],
                        metallic,
                        transmission: if thin_glass { 1. } else { 0. },
                        roughness: if thin_glass { 0. } else { 0.8 },
                        specular: 1.,
                        ..matte()
                    }],
                    instances: &[pbr::Instance {
                        geometry: &chain,
                        motion_id: 1,
                        material: 0,
                        model: Mat4::IDENTITY,
                    }],
                    msaa: Msaa::Off,
                    max_error_pixels: 0.,
                    max_transparent_layers: 1,
                };
                let mut options = Settings {
                    intersection,
                    ..direct_only()
                };
                let light = [sun()];
                let lights: &[Light] = if thin_glass {
                    // Isolate the specular lobe under uniform radiance. A sheet
                    // changes the dielectric response, never the conductor's.
                    options.view = ViewMode::Reflections;
                    options.environment = [1.; 3];
                    options.reflections = Some(Reflections {
                        screen_steps: 0,
                        min_rate: 1.,
                        ..Default::default()
                    });
                    &[]
                } else {
                    &light
                };
                renderer
                    .render(&scene, &target, View::default(), options, lights)?
                    .wait()?;
                Ok(device.read_f32(renderer.linear().unwrap())?[8 * 17 + 8])
            };
            let dielectric = center(0.)?;
            let conductor = center(1.)?;
            if thin_glass {
                assert!(
                    (dielectric[0] - 1. / 13.).abs() < 0.002 && conductor[0] > 0.8,
                    "sheet {dielectric:?}, conductor {conductor:?}"
                );
            } else {
                assert!(dielectric[0] > 0.5 && conductor[0] > 0.1);
            }
            // A metallic mask blends two materials. A second application of
            // the mask to either lobe would produce a dark seam.
            for fraction in [0.25, 0.5, 0.75] {
                let actual = center(fraction)?;
                for i in 0..3 {
                    let expected = dielectric[i] * (1. - fraction) + conductor[i] * fraction;
                    assert!(
                        (actual[i] - expected).abs() < 0.002,
                        "{intersection:?}, sheet {thin_glass}, metallic {fraction}, channel {i}: {actual:?} vs {expected}"
                    );
                }
            }
        }
    }
    Ok(())
}

#[test]
fn hybrid_single_sun_occlusion_mask_and_reprojection() -> Result<()> {
    let ctx = graphics::context()?;
    let d = SamplingDevice::new(&ctx);
    let (atlas, ready) = pbr::Atlas::upload(&ctx, [])?;
    ready.wait()?;
    let mesh = Mesh::with_software_queries(&ctx, &vertices(), QUAD, None)?;
    let chain = LodChain::new(&mesh);
    let size = [63, 41];
    let target = ctx.create_texture(size[0], size[1])?;
    let mid = (size[1] / 2 * size[0] + size[0] / 2) as usize;
    let mut reference = None;
    for backend in modes(&d) {
        let mut renderer = Renderer::new(&ctx);
        let mut settings = Settings {
            intersection: backend,
            ..direct_only()
        };
        let mut render =
            |x: f32, block: pbr::Material, options: Settings, lamps: &[Light]| -> Result<_> {
                let instances = [
                    pbr::Instance {
                        geometry: &chain,
                        motion_id: 8,
                        material: 0,
                        model: Mat4::IDENTITY,
                    },
                    pbr::Instance {
                        geometry: &chain,
                        motion_id: 17,
                        material: 1,
                        model: Mat4::from_translation(Vec3::new(x, 0., 1.))
                            * Mat4::from_scale(Vec3::new(-0.12, 0.22, 2.)),
                    },
                ];
                let scene = pbr::Scene {
                    atlas: &atlas,
                    materials: &[matte(), block],
                    instances: &instances,
                    msaa: Msaa::Off,
                    max_error_pixels: 0.,
                    max_transparent_layers: 2,
                };
                renderer
                    .render(&scene, &target, View::default(), options, lamps)?
                    .wait()?;
                let report = renderer.report().unwrap();
                assert_eq!(report.intersection, backend);
                let pixels = d.read_f32(renderer.linear().unwrap())?;
                assert!(pixels.iter().flatten().all(|v| v.is_finite()));
                Ok((pixels, report))
            };
        let blocker = || pbr::Material {
            ray_visibility: pbr::RayVisibility::Secondary,
            ..matte()
        };
        let (occluded, first) = render(0., blocker(), settings, &[sun()])?;
        assert!(!first.history_valid);
        assert!(
            occluded[mid][0] < 1e-6,
            "{backend:?} missing blocker {:?}",
            occluded[mid]
        );
        assert!(
            (occluded[mid + 12][0] - 1.).abs() < 0.003,
            "sun missing or double counted {:?}",
            occluded[mid + 12]
        );
        capture(&target, size, &format!("shadow-{backend:?}"))?;
        if let Some(other) = reference {
            for (a, b) in occluded.iter().zip::<Vec<[f32; 4]>>(other) {
                assert!(
                    (a[0] - b[0]).abs() < 0.001,
                    "silhouette mismatch {a:?} {b:?}"
                );
            }
        }
        reference = Some(occluded);
        let (lit, _) = render(2.5, blocker(), settings, &[sun()])?;
        assert!(
            (lit[mid][0] - 1.).abs() < 0.003,
            "stale occlusion {:?}",
            lit[mid]
        );
        let (_, stable) = render(2.5, blocker(), settings, &[sun()])?;
        assert!(stable.history_valid);
        // A day/night change moves the separate key, never a reservoir
        // light ID. Re-evaluate this frame's light without losing history.
        let rotated = Light::new(
            LightKind::Directional {
                direction: [0.6, 0., -0.8],
            },
            [std::f32::consts::PI; 3],
        );
        let (changed, report) = render(2.5, blocker(), settings, &[rotated])?;
        assert!(report.history_valid);
        assert!((changed[mid][0] - 0.8).abs() < 0.003);
        let mut sky = settings;
        sky.environment = [0.05; 3];
        let (_, added) = render(2.5, blocker(), sky, &[rotated])?;
        assert!(!added.history_valid);
        sky.environment = [0.06; 3];
        let (_, animated) = render(2.5, blocker(), sky, &[sun()])?;
        assert!(animated.history_valid);
        let mut excluded = blocker();
        excluded.exclude_from_nee = true;
        let (visible, _) = render(0., excluded, settings, &[sun()])?;
        assert!((visible[mid][0] - 1.).abs() < 0.003);
        let mut fraction = blocker();
        fraction.color[3] = 0.35;
        fraction.blend = true;
        let (transmitted, _) = render(0., fraction, settings, &[sun()])?;
        assert!(
            (transmitted[mid][0] - 0.65).abs() < 0.004,
            "coverage at shared edge {:?}",
            transmitted[mid]
        );
        // Route the same light through RIS and both reuse passes. A
        // fully valid single source has unit generalized inverse mass.
        settings.direct.key = KeyLight::None;
        for frame in 0..3 {
            let (di, r) = render(2.5, blocker(), settings, &[sun()])?;
            assert_eq!(r.history_valid, frame != 0);
            assert!(
                (di[mid][0] - 1.).abs() < 0.003,
                "DI frame {frame} {:?}",
                di[mid]
            );
        }
        let (off, r) = render(2.5, blocker(), settings, &[])?;
        assert!(!r.history_valid);
        assert_eq!(off[mid][0], 0.);
        settings.generation += 1;
        let (_, r) = render(0., blocker(), settings, &[])?;
        assert!(!r.history_valid);
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn hybrid_auto_omm_and_exact_cutout_fallback_agree() -> Result<()> {
    let ctx = graphics::context()?;
    let device = SamplingDevice::new(&ctx);
    if !pbr::BlockFormat::Bc7.supported(&ctx) {
        return Ok(());
    }
    let atlas = super::cutouts::alpha_atlas(&ctx, false)?;
    let base = Mesh::with_software_queries(&ctx, &vertices(), QUAD, None)?;
    let (points, indices) = super::cutouts::tiled_vertices();
    let tiles = Mesh::with_software_queries(&ctx, &points, &indices, None)?;
    let mut blocked = super::cutouts::repeated_mask();
    blocked.cutoff = Some(0.5);
    blocked.ray_visibility = pbr::RayVisibility::Secondary;
    let a = LodChain::new(&base);
    let b = LodChain::new(&tiles);
    let items = [
        pbr::Instance {
            motion_id: 1,
            geometry: &a,
            material: 0,
            model: Mat4::IDENTITY,
        },
        pbr::Instance {
            motion_id: 2,
            geometry: &b,
            material: 1,
            model: Mat4::from_translation(Vec3::Z),
        },
        pbr::Instance {
            motion_id: 3,
            geometry: &b,
            material: 1,
            model: Mat4::from_translation(Vec3::new(200., 0., 1.)),
        },
    ];
    let mut renderer = Renderer::new(&ctx);
    let size = [85, 47];
    let target = ctx.create_texture(size[0], size[1])?;
    let mut reference = None;
    for backend in [Intersection::Auto, Intersection::Software] {
        let scene = pbr::Scene {
            atlas: &atlas,
            materials: &[matte(), blocked.clone()],
            instances: &items,
            msaa: Msaa::Off,
            max_error_pixels: 0.,
            max_transparent_layers: 1,
        };
        let settings = Settings {
            intersection: backend,
            ..direct_only()
        };
        renderer
            .render(&scene, &target, View::default(), settings, &[sun()])?
            .wait()?;
        let report = renderer.report().unwrap();
        let mapped = backend == Intersection::Auto && device.supports_opacity_micromaps();
        assert_eq!(
            report.opacity_micromaps_supported,
            device.supports_opacity_micromaps()
        );
        assert_eq!(report.opacity_mapped_triangles, if mapped { 32 } else { 0 });
        let pixels = device.read_f32(renderer.linear().unwrap())?;
        let id = 23 * 85;
        assert!(
            pixels[id + 18][0] > 0.98 && pixels[id + 65][0] < 0.01,
            "{report:?} {:?} {:?}",
            pixels[id + 18],
            pixels[id + 65]
        );
        if let Some(other) = reference {
            for (i, (a, b)) in pixels.iter().zip::<Vec<[f32; 4]>>(other).enumerate() {
                assert!(
                    (a[0] - b[0]).abs() < 0.002,
                    "alpha coverage mismatch at {i}: {a:?} {b:?}"
                );
            }
        }
        eprintln!("{backend:?}: {report:?}");
        capture(&target, size, &format!("cutout-{backend:?}"))?;
        reference = Some(pixels);
    }
    ctx.check_validation()?;
    Ok(())
}

/// A perfect plane reflects an off-camera white panel behind the
/// receiver. No direction should see more than its unit radiance.
// A small light with no other illuminated objects. In a perfect mirror
// both the black surround and the visible emission are deterministic.
#[test]
fn hybrid_reflected_emitter_keeps_its_support_after_reconstruction() -> Result<()> {
    let ctx = graphics::context()?;
    let dev = SamplingDevice::new(&ctx);
    let (atlas, ready) = pbr::Atlas::upload(&ctx, [])?;
    ready.wait()?;
    let mesh = Mesh::with_software_queries(&ctx, &vertices(), QUAD, None)?;
    let chain = LodChain::new(&mesh);
    let materials = [
        pbr::Material {
            metallic: 1.,
            roughness: 0.,
            ..matte()
        },
        pbr::Material {
            color: [0., 0., 0., 1.],
            emissive: [1., 0.5, 0.],
            emissive_strength: 1.,
            ray_visibility: pbr::RayVisibility::Secondary,
            ..matte()
        },
    ];
    let instances = [0, 1].map(|i| pbr::Instance {
        material: i,
        geometry: &chain,
        motion_id: i as u64 + 1,
        model: if i == 0 {
            Mat4::IDENTITY
        } else {
            Mat4::from_translation(Vec3::Z * 2.) * Mat4::from_scale(Vec3::new(0.03, 0.3, 1.))
        },
    });
    let scene = pbr::Scene {
        instances: &instances,
        materials: &materials,
        atlas: &atlas,
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    let target = ctx.create_texture(96, 64)?;
    let view = View {
        camera: Mat4::from_translation(-Vec3::Z),
        vertical_fov: 0.6,
        ..View::default()
    };
    let cfg = Settings {
        specular: Denoiser::Nrd,
        indirect: Cascades {
            levels: 1,
            ..Default::default()
        },
        reflections: Some(Reflections {
            screen_steps: 0,
            ..Default::default()
        }),
        ..direct_only()
    };
    let mut renderer = Renderer::new(&ctx);
    renderer
        .render(
            &scene,
            &target,
            view,
            Settings {
                specular: Denoiser::Off,
                ..cfg
            },
            &[],
        )?
        .wait()?;
    let reference = dev.read_f32(renderer.linear().unwrap())?;
    assert!(reference[32 * 96 + 48][0] > 0.99 && reference[32 * 96 + 42][0] < 0.001);
    let mut renderer = Renderer::new(&ctx);
    for _ in 0..4 {
        renderer.render(&scene, &target, view, cfg, &[])?.wait()?;
    }
    let active = renderer.report().unwrap().specular;
    if active == Denoiser::Nrd {
        let pixels = dev.read_f32(renderer.linear().unwrap())?;
        let l = pixels[32 * 96 + 48];
        assert!(
            l[0] > 0.99 && (l[1] - 0.5).abs() < 0.004 && l[2] < 0.001,
            "center {l:?}"
        );
        // Compare against geometric support without coverage jitter.
        let leak = pixels
            .iter()
            .zip(&reference)
            .filter(|(_, r)| r[0] < 0.001)
            .map(|(q, _)| q[0])
            .fold(0., f32::max);
        assert!(leak < 0.001, "reflected emitter outside its support {leak}");
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn hybrid_diffuse_probe_resolves_a_light_in_a_mirror() -> Result<()> {
    let Some((ctx, dev)) = device()? else {
        return Ok(());
    };
    let (atlas, ready) = pbr::Atlas::upload(&ctx, [])?;
    ready.wait()?;
    let quad = Mesh::with_software_queries(&ctx, &vertices(), QUAD, None)?;
    let chain = LodChain::new(&quad);
    let secondary = pbr::RayVisibility::Secondary;
    let materials = [
        pbr::Material {
            ray_visibility: pbr::RayVisibility::CameraOnly,
            roughness: 1.,
            ..matte()
        },
        pbr::Material {
            roughness: 0.,
            metallic: 1.,
            ray_visibility: secondary,
            ..matte()
        },
        pbr::Material {
            color: [0., 0., 0., 1.],
            emissive: [1.; 3],
            emissive_strength: 1.,
            ray_visibility: secondary,
            ..matte()
        },
    ];
    let instances = [0, 1, 2].map(|material| pbr::Instance {
        motion_id: material as u64 + 1,
        material,
        geometry: &chain,
        model: match material {
            1 => Mat4::from_translation(Vec3::Z),
            2 => Mat4::from_translation(-Vec3::Z) * Mat4::from_scale(Vec3::splat(3. / 8.)),
            _ => Mat4::IDENTITY,
        },
    });
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &materials,
        instances: &instances,
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    let mut renderer = Renderer::new(&ctx);
    let target = ctx.create_texture(192, 192)?;
    let mut cfg = Settings {
        indirect: Cascades {
            levels: 1,
            directions: 4,
            capacity: 8192,
            spacing: 0.2,
        },
        intersection: Intersection::Hardware,
        reflections: Some(Reflections {
            screen_steps: 0,
            min_rate: 1.,
            ..Default::default()
        }),
        diffuse: Denoiser::Nrd,
        ..direct_only()
    };
    cfg.filters.nrd.common.split_screen = 1.;
    let view = View {
        vertical_fov: 0.025,
        ..View::default()
    };
    renderer.render(&scene, &target, view, cfg, &[])?.wait()?;
    if renderer.report().unwrap().diffuse != Denoiser::Nrd {
        assert_ne!(
            std::env::var("TILEINK_REQUIRE_NRD_CONTROLS").as_deref(),
            Ok("1")
        );
        return Ok(());
    }
    let samples = dev.read_f32(renderer.linear().unwrap())?;
    let mean = samples.iter().map(|p| p[0]).sum::<f32>() / samples.len() as f32;
    let peak = samples.iter().map(|p| p[0]).fold(0., f32::max);
    // The mirrored square has half extent 1.5 at distance 3. Integrate
    // the projected solid angle of its four symmetric spherical edges.
    let t = 0.5_f32.hypot(1.);
    let expected = 2. / std::f32::consts::PI * (0.5 / t).atan() / t;
    assert!(
        (mean - expected).abs() < 0.025 && peak < 1.001,
        "mean {mean}, peak {peak}"
    );
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn hybrid_split_intervals_keep_indirect_energy_and_forget_disappearing_surfaces() -> Result<()> {
    let ctx = graphics::context()?;
    let device = SamplingDevice::new(&ctx);
    let (atlas, ready) = pbr::Atlas::upload(&ctx, [])?;
    ready.wait()?;
    let mesh = Mesh::with_software_queries(&ctx, &vertices(), QUAD, None)?;
    let chain = LodChain::new(&mesh);
    let size = [47, 31];
    let target = ctx.create_texture(size[0], size[1])?;
    let receiver = pbr::Material {
        exclude_from_nee: true,
        ..matte()
    };
    let reflector = pbr::Material {
        ray_visibility: pbr::RayVisibility::Secondary,
        color: [0.25, 0.5, 1., 1.],
        ..matte()
    };
    let materials = [receiver, reflector];
    let light = Light::new(
        LightKind::Directional {
            direction: [0., 0., 1.],
        },
        [std::f32::consts::PI; 3],
    );
    for mode in modes(&device) {
        let mut renderer = Renderer::new(&ctx);
        let mut options = Settings {
            intersection: mode,
            view: ViewMode::Indirect,
            ..direct_only()
        };
        options.indirect = Cascades {
            directions: 5,
            levels: 3,
            capacity: 1024,
            spacing: 0.10,
        };
        for distance in [0.25, 1.25, 2.5, 0.] {
            let items = [
                pbr::Instance {
                    motion_id: 1,
                    geometry: &chain,
                    material: 0,
                    model: Mat4::IDENTITY,
                },
                pbr::Instance {
                    motion_id: 2,
                    geometry: &chain,
                    material: 1,
                    model: Mat4::from_translation(Vec3::Z * distance)
                        * Mat4::from_scale(Vec3::splat(100.)),
                },
            ];
            let scene = pbr::Scene {
                atlas: &atlas,
                materials: &materials,
                instances: &items[..if distance > 0. { 2 } else { 1 }],
                msaa: Msaa::Off,
                max_error_pixels: 0.,
                max_transparent_layers: 1,
            };
            renderer
                .render(&scene, &target, View::default(), options, &[light])?
                .wait()?;
            let pixels = device.read_f32(renderer.linear().unwrap())?;
            assert!(pixels.iter().flatten().all(|v| v.is_finite()));
            let mean = pixels.iter().map(|v| v[2]).sum::<f32>() / pixels.len() as f32;
            if distance > 0. {
                assert!(
                    (0.97..1.001).contains(&mean),
                    "{mode:?} at {distance}: {mean}"
                );
                assert!(pixels.iter().all(
                    |v| (v[0] - 0.25 * v[2]).abs() < 0.001 && (v[1] - 0.5 * v[2]).abs() < 0.001
                ));
            } else {
                assert_eq!(mean, 0., "stale probe after deleting the bounce surface");
            }
        }
    }
    ctx.check_validation()?;
    Ok(())
}

/// Linear green channel of the `indirect_far_field` snapshot [H26]. Both
/// halves of its ceiling return 0.5. With four levels and 64 base slots
/// only one coarsest probe fits, while the floor spans several LODs.
#[test]
fn hybrid_split_keeps_far_rays_when_parent_storage_fills() -> Result<()> {
    let ctx = graphics::context()?;
    let dev = SamplingDevice::new(&ctx);
    let (atlas, ready) = pbr::Atlas::upload(&ctx, [])?;
    ready.wait()?;
    let mesh = Mesh::with_software_queries(&ctx, &vertices(), QUAD, None)?;
    let chain = LodChain::new(&mesh);
    let target = ctx.create_texture(160, 90)?;
    let view = View {
        camera: Mat4::from_rotation_x(0.36) * Mat4::from_translation(Vec3::NEG_Z * 5.),
        vertical_fov: 2. * 0.36_f32.atan(),
        ..View::default()
    };
    let materials = [
        pbr::Material {
            ray_visibility: pbr::RayVisibility::CameraOnly,
            ..matte()
        },
        pbr::Material {
            color: [0.5, 0.5, 0.5, 1.],
            ..matte()
        },
    ];
    let plane = |material, height, side: f32| pbr::Instance {
        geometry: &chain,
        motion_id: material as u64 + 1,
        material,
        model: Mat4::from_translation(Vec3::Y * height)
            * Mat4::from_rotation_x(if material == 0 {
                -std::f32::consts::FRAC_PI_2
            } else {
                std::f32::consts::FRAC_PI_2
            })
            * Mat4::from_scale(Vec3::splat(side / 8.)),
    };
    let instances = [plane(0, -1.15, 300.), plane(1, 32., 2048.)];
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &materials,
        instances: &instances,
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    let sun = Light::new(
        LightKind::Directional {
            direction: Vec3::Y.to_array(),
        },
        [std::f32::consts::PI; 3],
    );
    for intersection in modes(&dev) {
        let mut renderer = Renderer::new(&ctx);
        let settings = Settings {
            intersection,
            view: ViewMode::Indirect,
            indirect: Cascades {
                capacity: 64,
                ..Default::default()
            },
            ..direct_only()
        };
        renderer
            .render(&scene, &target, view, settings, &[sun])?
            .wait()?;
        let data = dev.read_f32(renderer.linear().unwrap())?;
        // Average along a row to separate an interval lost across its
        // entire width from the few grazing rays that miss the finite panel.
        let green = data
            .as_chunks::<160>()
            .0
            .iter()
            .map(|row| row[40..120].iter().map(|p| p[1]).sum::<f32>() / 80.);
        let worst = green
            .enumerate()
            .skip(10)
            .take(70)
            .map(|(y, g)| (y, (g - 0.5).abs()))
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .unwrap();
        eprintln!(
            "{intersection:?} worst far interval row {} error {}",
            worst.0, worst.1
        );
        assert!(
            worst.1 < 0.025,
            "{intersection:?} lost distant indirect light at row {}",
            worst.0
        );
    }
    ctx.check_validation()?;
    Ok(())
}

/// Unit irradiance reflected between parallel planes [H27]. A narrow
/// glossy lobe conserves its energy but needs to be integrated over a
/// probe bin before reconstruction turns a single sample into a patch.
#[test]
fn hybrid_probe_glossy_return_does_not_create_bright_cells() -> Result<()> {
    let ctx = graphics::context()?;
    let dev = SamplingDevice::new(&ctx);
    let (atlas, ready) = pbr::Atlas::upload(&ctx, [])?;
    ready.wait()?;
    let mesh = Mesh::with_software_queries(&ctx, &vertices(), QUAD, None)?;
    let chain = LodChain::new(&mesh);
    let materials = [
        pbr::Material {
            ray_visibility: pbr::RayVisibility::CameraOnly,
            ..matte()
        },
        pbr::Material {
            roughness: 0.1,
            metallic: 1.,
            ray_visibility: pbr::RayVisibility::Secondary,
            ..matte()
        },
    ];
    let instances = [
        Mat4::IDENTITY,
        Mat4::from_translation(Vec3::Z) * Mat4::from_scale(Vec3::splat(100.)),
    ]
    .into_iter()
    .enumerate()
    .map(|(material, model)| pbr::Instance {
        motion_id: material as u64 + 1,
        model,
        material,
        geometry: &chain,
    })
    .collect::<Vec<_>>();
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &materials,
        instances: &instances,
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    let target = ctx.create_texture(144, 108)?;
    let view = View {
        vertical_fov: 0.6,
        ..View::default()
    };
    for intersection in modes(&dev) {
        let mut renderer = Renderer::new(&ctx);
        let settings = Settings {
            intersection,
            view: ViewMode::Indirect,
            indirect: Cascades {
                spacing: 0.4,
                ..Default::default()
            },
            ..direct_only()
        };
        let light = Light::new(
            LightKind::Directional {
                direction: [0., 0., 1.],
            },
            [std::f32::consts::PI; 3],
        );
        let mut peak = 0.0_f32;
        let mut average = 0.0;
        for _ in 0..8 {
            renderer
                .render(&scene, &target, view, settings, &[light])?
                .wait()?;
            let pixels = dev.read_f32(renderer.linear().unwrap())?;
            let interior = pixels.as_chunks::<144>().0[18..90]
                .iter()
                .flat_map(|row| &row[24..120]);
            for pixel in interior {
                peak = peak.max(pixel[0]);
                average += pixel[0];
            }
        }
        // The unit conductor returns the source flux to the opposite
        // Lambertian plane. Allow finite angular quadrature and masking.
        average /= 8. * 72. * 96.;
        eprintln!("{intersection:?} glossy probe mean {average} peak {peak}");
        assert!(
            (0.75..1.25).contains(&average),
            "glossy probe flux {average}"
        );
        assert!(peak < 2., "glossy probe bright cell {peak}");
    }
    ctx.check_validation()?;
    Ok(())
}

/// A Lambertian plane lit by two half-planes has a continuous red/blue
/// transition. Sampling a single world cell produces a false hard edge
/// exactly where the camera crosses the x=0 probe boundary.
#[test]
fn hybrid_split_irradiance_is_continuous_across_cells() -> Result<()> {
    let ctx = graphics::context()?;
    let d = SamplingDevice::new(&ctx);
    let (atlas, ready) = pbr::Atlas::upload(&ctx, [])?;
    ready.wait()?;
    let mesh = Mesh::with_software_queries(&ctx, &vertices(), QUAD, None)?;
    let chain = LodChain::new(&mesh);
    let [w, h] = [160, 112];
    let target = ctx.create_texture(w, h)?;
    let materials = [
        pbr::Material {
            exclude_from_nee: true,
            ..matte()
        },
        pbr::Material {
            ray_visibility: pbr::RayVisibility::Secondary,
            color: [1., 0., 0., 1.],
            ..matte()
        },
        pbr::Material {
            ray_visibility: pbr::RayVisibility::Secondary,
            color: [0., 0., 1., 1.],
            ..matte()
        },
    ];
    let plane = |material: usize, x: f32| pbr::Instance {
        motion_id: material as u64 + 1,
        geometry: &chain,
        material,
        model: Mat4::from_translation(Vec3::new(x, 0., 0.75))
            * Mat4::from_scale(Vec3::new(12., 12., 1.)),
    };
    let instances = [
        pbr::Instance {
            motion_id: 1,
            geometry: &chain,
            material: 0,
            model: Mat4::IDENTITY,
        },
        plane(1, -48.),
        plane(2, 48.),
    ];
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &materials,
        instances: &instances,
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    let lamp = Light::new(
        LightKind::Directional {
            direction: [0., 0., 1.],
        },
        [std::f32::consts::PI; 3],
    );
    for mode in modes(&d) {
        let mut renderer = Renderer::new(&ctx);
        let settings = Settings {
            intersection: mode,
            view: ViewMode::Indirect,
            indirect: Cascades {
                spacing: 0.75,
                capacity: 512,
                ..Default::default()
            },
            ..direct_only()
        };
        for shift in [0., 0.27] {
            let mut view = View::default();
            view.camera.w_axis.x = shift;
            renderer
                .render(&scene, &target, view, settings, &[lamp])?
                .wait()?;
            let pixels = d.read_f32(renderer.linear().unwrap())?;
            let mean = |x: usize| -> f32 {
                (21..91).map(|y| pixels[y * w as usize + x][2]).sum::<f32>() / 70.
            };
            let edge = (36..124)
                .map(|x| (mean(x + 1) - mean(x)).abs())
                .fold(0., f32::max);
            eprintln!("split irradiance {mode:?}, shift {shift}, peak step {edge:.5}");
            assert!(edge < 0.06, "{mode:?} discontinuity {edge} at {shift}");
            assert!(mean(36) < 0.18 && mean(124) > 0.8, "lost color contrast");
            for y in 25..87 {
                for x in 35..125 {
                    let [r, g, b, _] = pixels[y * w as usize + x];
                    // The grazing Fresnel term of each reflector is achromatic.
                    assert!(
                        g < 0.001 && (0.96..=1.001).contains(&(r + b)),
                        "lost energy: {r} {g} {b}"
                    );
                }
            }
        }
    }
    ctx.check_validation()?;
    Ok(())
}

/// Neighboring diffuse receivers can be parallel and occupy one cell, but
/// see opposite sides of a reflector. Their colors must not bleed together.
#[test]
fn hybrid_split_parallel_surfaces_keep_their_own_irradiance() -> Result<()> {
    let ctx = graphics::context()?;
    let d = SamplingDevice::new(&ctx);
    let (atlas, ready) = pbr::Atlas::upload(&ctx, [])?;
    ready.wait()?;
    let mesh = Mesh::with_software_queries(&ctx, &vertices(), QUAD, None)?;
    let chain = LodChain::new(&mesh);
    let target = ctx.create_texture(128, 80)?;
    let secondary = |color| pbr::Material {
        color,
        exclude_from_nee: true,
        ray_visibility: pbr::RayVisibility::Secondary,
        ..matte()
    };
    let materials = [
        pbr::Material {
            ray_visibility: pbr::RayVisibility::CameraOnly,
            ..matte()
        },
        secondary([1., 0., 0., 1.]),
        secondary([0., 0., 1., 1.]),
    ];
    let plane = |motion_id, material, x, z, scale| pbr::Instance {
        motion_id,
        geometry: &chain,
        material,
        model: Mat4::from_translation(Vec3::new(x, 0., z))
            * Mat4::from_scale(Vec3::new(scale, scale, 1.)),
    };
    let instances = [
        plane(1, 0, -4., 0., 1.),
        plane(2, 0, 4., 0.375, 1.),
        plane(3, 1, 0., 0.1875, 12.),
        plane(4, 2, 0., 0.75, 12.),
    ];
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &materials,
        instances: &instances,
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    let lamp = Light::new(
        LightKind::Directional {
            direction: [0., 0., 1.],
        },
        [std::f32::consts::PI; 3],
    );
    for mode in modes(&d) {
        let mut renderer = Renderer::new(&ctx);
        let settings = Settings {
            intersection: mode,
            view: ViewMode::Indirect,
            indirect: Cascades {
                levels: 1,
                spacing: 0.75,
                capacity: 512,
                ..Default::default()
            },
            ..direct_only()
        };
        renderer
            .render(&scene, &target, View::default(), settings, &[lamp])?
            .wait()?;
        let pixels = d.read_f32(renderer.linear().unwrap())?;
        for y in 12..68 {
            for x in 56..72 {
                let [red, _, blue, _] = pixels[128 * y + x];
                let (own, other) = if x < 64 { (red, blue) } else { (blue, red) };
                assert!(
                    own > 0.96 && other < 0.001,
                    "{mode:?} at {x} {y}: {red}, {blue}"
                );
            }
        }
    }
    ctx.check_validation()?;
    Ok(())
}

/// A plate over one quadrant must only darken the receiver. The visible
/// floor beyond the corner should approach open sky without radial spikes.
/// A camera-only foreground step changes screen-space visibility but
/// never hides the secondary reflector. The local diffuse measurements
/// should stay constant even near that step when AO is enabled.
#[test]
fn hybrid_diffuse_probe_does_not_count_occlusion_twice() -> Result<()> {
    let Some((ctx, dev)) = device()? else {
        return Ok(());
    };
    let (atlas, ready) = pbr::Atlas::upload(&ctx, [])?;
    ready.wait()?;
    let mesh = Mesh::with_software_queries(&ctx, &vertices(), QUAD, None)?;
    let chain = LodChain::new(&mesh);
    let target = ctx.create_texture(192, 144)?;
    let materials = [
        pbr::Material {
            ray_visibility: pbr::RayVisibility::CameraOnly,
            ..matte()
        },
        pbr::Material {
            ray_visibility: pbr::RayVisibility::Secondary,
            ..matte()
        },
    ];
    let instances = [
        Mat4::IDENTITY,
        Mat4::from_translation(Vec3::new(-4., 4., 0.28)),
        Mat4::from_translation(Vec3::Z * 0.9) * Mat4::from_scale(Vec3::splat(100.)),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, model)| pbr::Instance {
        motion_id: 1 + i as u64,
        model,
        material: usize::from(i == 2),
        geometry: &chain,
    })
    .collect::<Vec<_>>();
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &materials,
        instances: &instances,
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    let light = Light::new(
        LightKind::Directional {
            direction: [0., 0., 1.],
        },
        [std::f32::consts::PI; 3],
    );
    let mut options = Settings {
        indirect: Cascades {
            levels: 1,
            directions: 4,
            capacity: 1024,
            spacing: 1.,
        },
        intersection: Intersection::Hardware,
        // Include a sampled sky so the frame exercises RELAX even with
        // an exact directional light.
        environment: [0.01; 3],
        diffuse: Denoiser::Nrd,
        ..direct_only()
    };
    options.filters.nrd.common.split_screen = 1.;
    let mut energy = [0.; 2];
    for (i, radius) in [0., 0.84].into_iter().enumerate() {
        let mut renderer = Renderer::new(&ctx);
        options.occlusion.radius = radius;
        renderer
            .render(&scene, &target, View::default(), options, &[light])?
            .wait()?;
        if renderer.report().unwrap().diffuse != Denoiser::Nrd {
            assert_ne!(
                std::env::var("TILEINK_REQUIRE_NRD_CONTROLS").as_deref(),
                Ok("1")
            );
            return Ok(());
        }
        let samples = dev.read_f32(renderer.linear().unwrap())?;
        let mut sum = 0.;
        for y in 20..54 {
            for x in 97..100 {
                sum += samples[y * 192 + x][0];
            }
        }
        energy[i] = sum / (34. * 3.);
    }
    assert!(
        energy[0] > 0.1 && energy[1] > 0.9 * energy[0],
        "local energy {energy:?}"
    );
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn hybrid_gtao_avoids_corner_spokes_and_screen_edge_bleeding() -> Result<()> {
    let ctx = graphics::context()?;
    let d = SamplingDevice::new(&ctx);
    let (atlas, ready) = pbr::Atlas::upload(&ctx, [])?;
    ready.wait()?;
    let mesh = Mesh::with_software_queries(&ctx, &vertices(), QUAD, None)?;
    let chain = LodChain::new(&mesh);
    let target = ctx.create_texture(192, 144)?;
    let instances = [
        pbr::Instance {
            motion_id: 1,
            geometry: &chain,
            material: 0,
            model: Mat4::IDENTITY,
        },
        pbr::Instance {
            motion_id: 2,
            geometry: &chain,
            material: 0,
            model: Mat4::from_translation(Vec3::new(-4., 4., 0.28)),
        },
    ];
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &[matte()],
        instances: &instances,
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    let mut renderer = Renderer::new(&ctx);
    let mut settings = Settings {
        view: ViewMode::AmbientOcclusion,
        ..direct_only()
    };
    for radius in [0., 0.84, 1.3] {
        settings.occlusion.radius = radius;
        renderer
            .render(&scene, &target, View::default(), settings, &[])?
            .wait()?;
        let pixels = d.read_f32(renderer.linear().unwrap())?;
        let v = |x: usize, y: usize| pixels[y * 192 + x][0];
        if radius == 0. {
            assert!(pixels.iter().all(|p| p[0] == 1.));
            continue;
        }
        assert!(
            v(95, 71) > 0.999 && v(183, 28) > 0.999,
            "edge leak or self shadow, foreground {}, background {}",
            v(95, 71),
            v(183, 28)
        );
        assert!(v(97, 45) < 0.85, "lost contact darkening");
        let mut peak = 0.0_f32;
        let mut energy = 0.;
        for y in 46..94 {
            for x in 100..150 {
                let d2 = v(x - 1, y) + v(x + 1, y) - 2. * v(x, y);
                peak = peak.max(d2.abs());
                energy += d2 * d2;
            }
        }
        let rms = (energy / (48. * 50.)).sqrt();
        eprintln!("GTAO radius {radius}, second difference peak {peak:.5}, RMS {rms:.5}");
        assert!(
            peak < 0.045 && rms < 0.007,
            "spikes across the plane: {peak}, {rms}"
        );
    }
    ctx.check_validation()?;
    Ok(())
}

/// Crossing the end of an upright panel along a flat floor gives one
/// occlusion trough. Excess total variation catches broad light/dark
/// ripples even if every individual second difference is small.
#[test]
fn hybrid_gtao_grazing_floor_has_one_contact_trough() -> Result<()> {
    let ctx = graphics::context()?;
    let d = SamplingDevice::new(&ctx);
    let (atlas, ready) = pbr::Atlas::upload(&ctx, [])?;
    ready.wait()?;
    let mesh = Mesh::with_software_queries(&ctx, &vertices(), QUAD, None)?;
    let chain = LodChain::new(&mesh);
    let target = ctx.create_texture(240, 176)?;
    let view = View {
        camera: glam::camera::rh::view::look_at_mat4(Vec3::new(0., 2.6, 8.), Vec3::ZERO, Vec3::Y),
        vertical_fov: 0.105,
        ..View::default()
    };
    let mut renderer = Renderer::new(&ctx);
    let mut settings = Settings {
        view: ViewMode::AmbientOcclusion,
        ..direct_only()
    };
    let mut worst = 0.0_f32;
    let mut total = 0.;
    let mut strips = 0;
    for (angle, radius) in [(-0.31, 0.5), (0.45, 0.38)] {
        let rotation = Mat4::from_rotation_y(angle);
        let along = rotation.transform_vector3(Vec3::Z);
        let side = rotation.transform_vector3(Vec3::X);
        let instances = [
            pbr::Instance {
                motion_id: 1,
                geometry: &chain,
                material: 0,
                model: Mat4::from_rotation_x(-std::f32::consts::FRAC_PI_2),
            },
            pbr::Instance {
                motion_id: 2,
                geometry: &chain,
                material: 0,
                model: Mat4::from_cols(
                    (-along * 0.2).extend(0.),
                    (Vec3::Y * 0.2).extend(0.),
                    side.extend(0.),
                    ((along + Vec3::Y) * 0.8).extend(1.),
                ),
            },
        ];
        let scene = pbr::Scene {
            atlas: &atlas,
            materials: &[matte()],
            instances: &instances,
            msaa: Msaa::Off,
            max_error_pixels: 0.,
            max_transparent_layers: 1,
        };
        settings.occlusion.radius = radius;
        renderer.reset();
        renderer
            .render(&scene, &target, view, settings, &[])?
            .wait()?;
        let pixels = d.read_f32(renderer.linear().unwrap())?;
        for start in (4..44).step_by(4) {
            let strip = |y: usize| {
                (start..start + 4)
                    .map(|dx| {
                        let x = if angle < 0. { 120 + dx } else { 119 - dx };
                        pixels[y * 240 + x][0]
                    })
                    .sum::<f32>()
                    * 0.25
            };
            let mut last = strip(56);
            let first = last;
            let mut low = first;
            let mut variation = 0.;
            for y in 57..128 {
                let current = strip(y);
                variation += (current - last).abs();
                low = low.min(current);
                last = current;
            }
            if start == 4 {
                assert!(
                    low < 0.75 && first > 0.96 && last > low + 0.1,
                    "lost contact {low} {first} {last}"
                );
            }
            let excess = (variation - ((first - low) + (last - low))).max(0.);
            worst = worst.max(excess);
            total += excess;
            strips += 1;
        }
    }
    let mean = total / strips as f32;
    eprintln!("Grazing GTAO, excess variation peak {worst:.5}, mean {mean:.5}");
    assert!(
        worst < 0.055 && mean < 0.012,
        "rippling contact: {worst}, {mean}"
    );
    ctx.check_validation()?;
    Ok(())
}

/// A straight half-plane cuts a smooth segment out of a distant disk.
/// A filter that drops pairs of open rays produces a dark fringe inside
/// the penumbra even though the blocker has a single edge.
#[test]
fn hybrid_spatial_sun_preserves_open_samples_in_penumbra() -> Result<()> {
    let ctx = graphics::context()?;
    let d = SamplingDevice::new(&ctx);
    let (atlas, ready) = pbr::Atlas::upload(&ctx, [])?;
    ready.wait()?;
    let mesh = Mesh::with_software_queries(&ctx, &vertices(), QUAD, None)?;
    let chain = LodChain::new(&mesh);
    let target = ctx.create_texture(192, 144)?;
    let materials = [
        matte(),
        pbr::Material {
            ray_visibility: pbr::RayVisibility::Secondary,
            ..matte()
        },
    ];
    let view = View::default();
    let pitch = 6. * (view.vertical_fov * 0.5).tan() / 144.;
    for mode in modes(&d) {
        let mut renderer = Renderer::new(&ctx);
        for angle in [0., 0.47] {
            let instances = [
                pbr::Instance {
                    motion_id: 1,
                    geometry: &chain,
                    material: 0,
                    model: Mat4::IDENTITY,
                },
                pbr::Instance {
                    motion_id: 2,
                    geometry: &chain,
                    material: 1,
                    model: Mat4::from_rotation_z(angle)
                        * Mat4::from_translation(Vec3::new(-4., 0., 1.)),
                },
            ];
            let scene = pbr::Scene {
                atlas: &atlas,
                materials: &materials,
                instances: &instances,
                msaa: Msaa::Off,
                max_error_pixels: 0.,
                max_transparent_layers: 1,
            };
            for radius in [0., 0.06_f32] {
                let settings = Settings {
                    intersection: mode,
                    view: ViewMode::Direct,
                    direct: Direct {
                        angular_radius: radius,
                        ..Default::default()
                    },
                    shadows: Denoiser::Spatial,
                    ..direct_only()
                };
                renderer
                    .render(&scene, &target, view, settings, &[sun()])?
                    .wait()?;
                let pixels = d.read_f32(renderer.linear().unwrap())?;
                let mut peak = 0.0_f32;
                let mut error = 0.;
                let mut count = 0;
                for y in 16..128 {
                    let mut prev = 0.;
                    for x in 24..168 {
                        let v = pixels[192 * y + x][0];
                        let dist = ((x as f32 - 95.5) * angle.cos()
                            - (y as f32 - 71.5) * angle.sin())
                            * pitch;
                        if radius == 0. {
                            assert!((v - if dist > 0. { 1. } else { 0. }).abs() < 0.001);
                        } else if dist.abs() <= 2. * radius.tan() {
                            let t = (dist / radius.tan()).clamp(-1., 1.);
                            let lit =
                                0.5 + (t.asin() + t * (1. - t * t).sqrt()) / std::f32::consts::PI;
                            peak = peak.max(prev - v);
                            error += (lit - v).abs();
                            count += 1;
                        }
                        prev = v;
                    }
                }
                if radius > 0. {
                    let mae = error / count as f32;
                    eprintln!(
                        "penumbra {mode:?} angle {angle}, peak reversal {peak:.5}, MAE {mae:.5}"
                    );
                    assert!(mae < 0.09 && peak < 0.09, "noisy penumbra: {mae} {peak}");
                }
            }
        }
    }
    ctx.check_validation()?;
    Ok(())
}

/// A receiver at a convex corner can quantize to the same raster depth
/// as the exit face. Even the first subpixel on the near side must see
/// the entry normal, independent of draw order and the query backend.
#[test]
fn hybrid_silhouette_resolves_the_entry_face_at_subpixel_boundaries() -> Result<()> {
    let ctx = graphics::context()?;
    let d = SamplingDevice::new(&ctx);
    let (atlas, ready) = pbr::Atlas::upload(&ctx, [])?;
    ready.wait()?;
    let mesh = Mesh::with_software_queries(&ctx, &vertices(), QUAD, None)?;
    let chain = LodChain::new(&mesh);
    let target = ctx.create_texture(160, 128)?;
    let view = View {
        near: 0.02,
        ..Default::default()
    };
    let pitch = 6. * (view.vertical_fov * 0.5).tan() / 128.;
    let rot = Mat4::from_rotation_y(-0.24);
    let side = rot.transform_vector3(Vec3::X);
    let along = rot.transform_vector3(Vec3::Z);
    for mode in modes(&d) {
        let mut renderer = Renderer::new(&ctx);
        let settings = Settings {
            intersection: mode,
            view: ViewMode::Normal,
            ..direct_only()
        };
        for offset in [0.001, 0.125, -0.125] {
            let tip = Vec3::X * ((0.5 + offset) * pitch);
            let face = |motion_id, axis: Vec3, center: Vec3| pbr::Instance {
                motion_id,
                geometry: &chain,
                material: 0,
                model: Mat4::from_cols(
                    (axis * 0.125).extend(0.),
                    Vec3::Y.extend(0.),
                    axis.cross(Vec3::Y).extend(0.),
                    center.extend(1.),
                ),
            };
            let mut instances = [
                face(1, side, tip - 0.5 * side),
                face(2, -along, tip + 0.5 * along),
            ];
            for _ in 0..2 {
                let scene = pbr::Scene {
                    atlas: &atlas,
                    materials: &[matte()],
                    instances: &instances,
                    msaa: Msaa::Off,
                    max_error_pixels: 0.,
                    max_transparent_layers: 1,
                };
                renderer
                    .render(&scene, &target, view, settings, &[])?
                    .wait()?;
                let pixels = d.read_f32(renderer.linear().unwrap())?;
                let expected = if offset > 0. {
                    side * 0.5 + Vec3::splat(0.5)
                } else {
                    Vec3::ZERO
                };
                for y in 12..116 {
                    let normal = Vec3::from_slice(&pixels[y * 160 + 80]);
                    assert!(
                        normal.abs_diff_eq(expected, 0.001),
                        "{mode:?} offset {offset} at row {y}: expected {expected}, got {normal}"
                    );
                }
                instances.swap(0, 1);
            }
        }
    }
    ctx.check_validation()?;
    Ok(())
}

fn colored(rgb: [f32; 3]) -> pbr::Material {
    pbr::Material {
        emissive: rgb,
        emissive_strength: 1.,
        exclude_from_nee: true,
        ..matte()
    }
}
/// A rough green receiver sees a red mesh light and blue sky through its
/// dielectric lobe. Neither color can arrive through the diffuse albedo.
/// Reusing a diffuse ray for reflection must keep these samples in the
/// filtered reflection layer, including when only a quarter are traced.
#[test]
fn hybrid_compact_emitter_keeps_thin_cast_shadow_on_plain_receiver() -> Result<()> {
    let ctx = graphics::context()?;
    let device = SamplingDevice::new(&ctx);
    let (atlas, ready) = pbr::Atlas::upload(&ctx, [])?;
    ready.wait()?;
    let mesh = Mesh::with_software_queries(&ctx, &vertices(), QUAD, None)?;
    let chain = LodChain::new(&mesh);
    let materials = [
        pbr::Material {
            specular: 0.5,
            roughness: 0.6,
            ..matte()
        },
        pbr::Material {
            color: [0., 0., 0., 1.],
            ..matte()
        },
        pbr::Material {
            color: [0., 0., 0., 1.],
            emissive: [1.; 3],
            emissive_strength: 120.,
            exclude_from_nee: false,
            ..matte()
        },
    ];
    let placed = |material, x, z, width, height| pbr::Instance {
        geometry: &chain,
        motion_id: material as u64 + 1,
        material,
        model: Mat4::from_translation(Vec3::new(x, 0., z))
            * Mat4::from_scale(Vec3::new(width, height, 1.) / 8.),
    };
    // A narrow card halfway from the area source to the receiver.
    // Its projection on the receiver is centered at x=0, well away
    // from the card itself. There is no G-buffer edge at the umbra.
    let instances = [
        placed(0, 0., 0., 8., 8.),
        placed(1, 0.5, 0.5, 0.14, 1.),
        placed(2, 1., 1., 0.12, 0.12),
    ];
    let target = ctx.create_texture(144, 96)?;
    let unrelated = Light::new(
        LightKind::Point {
            position: [0., 0., -5.],
        },
        [8192.; 3],
    );
    for (intersection, max_roughness) in modes(&device)
        .into_iter()
        .flat_map(|mode| [(mode, 0.85), (mode, 0.5)])
    {
        // Below the receiver's roughness there are no specular paths. A
        // bright light under the plane dominates the global distribution,
        // but only the area source above it can illuminate the receiver.
        let outside_range = max_roughness < materials[0].roughness;
        let lamps = if outside_range {
            std::slice::from_ref(&unrelated)
        } else {
            &[]
        };
        let options = Settings {
            intersection,
            environment: [0.001; 3],
            specular: Denoiser::Nrd,
            diffuse: Denoiser::Nrd,
            reflections: Some(Reflections {
                screen_steps: 0,
                max_roughness,
                ..Default::default()
            }),
            indirect: Cascades {
                levels: 2,
                capacity: 128,
                ..Default::default()
            },
            ..direct_only()
        };
        let mut renderer = Renderer::new(&ctx);
        let mut sample =
            |items: &[pbr::Instance<'_>], lights: &[Light]| -> Result<(f32, f32, bool)> {
                // Reset history without destroying the NRD sessions. Their frame
                // counters must keep advancing when the light set changes.
                renderer.reset();
                let scene = pbr::Scene {
                    atlas: &atlas,
                    materials: &materials,
                    instances: items,
                    msaa: Msaa::Off,
                    max_error_pixels: 0.,
                    max_transparent_layers: 1,
                };
                for _ in 0..12 {
                    renderer
                        .render(&scene, &target, View::default(), options, lights)?
                        .wait()?;
                }
                let pixels = device.read_f32(renderer.linear().unwrap())?;
                let band = |x: usize| -> f32 {
                    pixels.as_chunks::<144>().0[36..60]
                        .iter()
                        .flat_map(|r| &r[x..x + 4])
                        .map(|p| p[1])
                        .sum::<f32>()
                        / 96.
                };
                let result = renderer.report().unwrap();
                Ok((
                    band(70),
                    band(62),
                    result.specular == Denoiser::Nrd && result.diffuse == Denoiser::Nrd,
                ))
            };
        let (dark, lit, filtered) = sample(&instances, lamps)?;
        let (open, _, clear) = sample(
            &[placed(0, 0., 0., 8., 8.), placed(2, 1., 1., 0.12, 0.12)],
            lamps,
        )?;
        if !(filtered && clear) {
            assert_ne!(std::env::var("TILEINK_REQUIRE_NRD").as_deref(), Ok("1"));
            continue;
        }
        assert!(
            lit > 0.01 && open > 0.025 && dark < 0.25 * open && dark < lit * 0.4,
            "{intersection:?}, roughness limit {max_roughness}: blocked {dark}, adjacent {lit}, unobstructed {open}"
        );
        // A separate directional key illuminates both bands uniformly. It
        // must not overwrite the area light or project its shadow twice.
        let (fill, bright, both) = sample(&instances, &[sun()])?;
        assert!(
            both && fill > dark + 0.5 && bright - fill > 0.5 * (lit - dark),
            "{intersection:?} with key {fill}, adjacent {bright}, without key {dark}, {lit}"
        );
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn hybrid_shared_ray_keeps_visible_lights_out_of_unfiltered_direct() -> Result<()> {
    let ctx = graphics::context()?;
    let dev = SamplingDevice::new(&ctx);
    let (atlas, ready) = pbr::Atlas::upload(&ctx, [])?;
    ready.wait()?;
    let mesh = Mesh::with_software_queries(&ctx, &vertices(), QUAD, None)?;
    let chain = LodChain::new(&mesh);
    let materials = [
        pbr::Material {
            color: [0., 1., 0., 1.],
            specular: 1.,
            ..matte()
        },
        pbr::Material {
            ray_visibility: pbr::RayVisibility::Secondary,
            exclude_from_nee: false,
            color: [0., 0., 0., 1.],
            emissive_strength: 2.,
            ..colored([1., 0., 0.])
        },
    ];
    let instances = [
        pbr::Instance {
            geometry: &chain,
            motion_id: 1,
            material: 0,
            model: Mat4::IDENTITY,
        },
        pbr::Instance {
            geometry: &chain,
            motion_id: 2,
            material: 1,
            model: Mat4::from_translation(Vec3::Z * 1.5) * Mat4::from_scale(Vec3::splat(0.4)),
        },
    ];
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &materials,
        instances: &instances,
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    let target = ctx.create_texture(96, 64)?;
    for intersection in modes(&dev) {
        let mut renderer = Renderer::new(&ctx);
        let mut cfg = Settings {
            intersection,
            environment: [0., 0., 1.],
            specular: Denoiser::Spatial,
            reflections: Some(Reflections {
                min_rate: 0.25,
                screen_steps: 0,
                ..Default::default()
            }),
            indirect: Cascades {
                levels: 2,
                capacity: 128,
                ..Default::default()
            },
            ..direct_only()
        };
        let mut sample = |options: Settings| -> Result<[f32; 2]> {
            renderer
                .render(&scene, &target, View::default(), options, &[])?
                .wait()?;
            let px = dev.read_f32(renderer.linear().unwrap())?;
            let mut mean = [0.; 2];
            for row in &px.as_chunks::<96>().0[20..44] {
                for p in &row[32..64] {
                    mean[0] += p[0] / (24. * 32.);
                    mean[1] += p[2] / (24. * 32.);
                }
            }
            Ok(mean)
        };
        cfg.view = ViewMode::Direct;
        let direct = sample(cfg)?;
        cfg.view = ViewMode::Reflections;
        let reflection = sample(cfg)?;
        assert!(
            direct.into_iter().all(|v| v.abs() < 1e-5),
            "{intersection:?} leaking direct {direct:?}, reflection {reflection:?}"
        );
        assert!(
            reflection.into_iter().all(|v| v > 0.002),
            "{intersection:?} missing reflection {reflection:?}"
        );
        cfg.view = ViewMode::Direct;
        cfg.reflections = None;
        let direct_only = sample(cfg)?;
        assert!(
            direct_only.into_iter().all(|v| v > 0.002),
            "{intersection:?} disabled reflections lost direct specular {direct_only:?}"
        );
    }
    ctx.check_validation()?;
    Ok(())
}
#[test]
fn hybrid_mirror_glass_and_discrete_reflection_layers() -> Result<()> {
    let ctx = graphics::context()?;
    let device = SamplingDevice::new(&ctx);
    let (atlas, ready) = pbr::Atlas::upload(&ctx, [])?;
    ready.wait()?;
    let mesh = Mesh::with_software_queries(&ctx, &vertices(), QUAD, None)?;
    let chain = LodChain::new(&mesh);
    let size = [99, 63];
    let target = ctx.create_texture(size[0], size[1])?;
    let mid = (size[1] / 2 * size[0] + size[0] / 2) as usize;
    let mirror = || pbr::Material {
        metallic: 1.,
        roughness: 0.,
        ..matte()
    };
    let glass = || pbr::Material {
        transmission: 1.,
        specular: 1.,
        ior: 1.5,
        roughness: 0.,
        ..matte()
    };
    let secondary = |color| pbr::Material {
        ray_visibility: pbr::RayVisibility::Secondary,
        ..colored(color)
    };
    let items = [
        pbr::Instance {
            geometry: &chain,
            motion_id: 1,
            material: 0,
            model: Mat4::IDENTITY,
        },
        pbr::Instance {
            geometry: &chain,
            motion_id: 2,
            material: 1,
            model: Mat4::from_translation(Vec3::Z * 1.5),
        },
        pbr::Instance {
            geometry: &chain,
            motion_id: 3,
            material: 2,
            model: Mat4::from_translation(-Vec3::Z * 1.5),
        },
    ];
    for mode in modes(&device) {
        let mut renderer = Renderer::new(&ctx);
        let mut settings = Settings {
            intersection: mode,
            reflections: Some(Reflections::default()),
            ..direct_only()
        };
        let mut render = |m: pbr::Material, options: Settings, name: &str| -> Result<[f32; 4]> {
            let palette = [m, secondary([1., 0., 0.]), secondary([0., 0., 1.])];
            let scene = pbr::Scene {
                atlas: &atlas,
                materials: &palette,
                instances: &items,
                msaa: Msaa::Off,
                max_error_pixels: 0.,
                max_transparent_layers: 4,
            };
            renderer
                .render(&scene, &target, View::default(), options, &[])?
                .wait()?;
            let pixels = device.read_f32(renderer.linear().unwrap())?;
            assert!(pixels.iter().flatten().all(|v| v.is_finite()));
            if !name.is_empty() {
                capture(&target, size, &format!("{name}-{mode:?}"))?;
            }
            Ok(pixels[mid])
        };
        let a = render(mirror(), settings, "mirror")?;
        assert!(
            (a[0] - 1.).abs() < 0.001 && a[1] + a[2] < 0.001,
            "mirror {mode:?} {a:?}"
        );
        // No thickness represents an entire pane. Its far face reflects
        // back into the first face, including repeated internal returns.
        let pane = render(glass(), settings, "glass")?;
        let r = 1. / 13.;
        assert!(
            (pane[0] - r).abs() < 0.001 && (pane[2] - (1. - r)).abs() < 0.001,
            "thin pane {mode:?} {pane:?}"
        );
        // A single open interface models only the first crossing.
        let interface = || pbr::Material {
            thickness: 0.02,
            open_interface: true,
            ..glass()
        };
        let b = render(interface(), settings, "")?;
        assert!(
            (b[0] - 0.04).abs() < 0.001 && (b[2] - 0.96).abs() < 0.001,
            "glass {mode:?} {b:?}"
        );
        settings.view = ViewMode::Reflections;
        let c = render(interface(), settings, "")?;
        assert!((c[0] - 0.04).abs() < 0.001 && c[2] == 0.);
        settings.view = ViewMode::Transmission;
        let d = render(interface(), settings, "")?;
        assert!(d[0] == 0. && (d[2] - 0.96).abs() < 0.001);
        // Disabling reflection queries leaves NEE enabled, including its
        // direct specular response to the red area emitter.
        settings.view = ViewMode::Reflections;
        settings.reflections = None;
        let dark = render(mirror(), settings, "")?;
        assert_eq!(dark, [0., 0., 0., 1.]);
    }
    ctx.check_validation()?;
    Ok(())
}

/// A single rough interface has two independent visible emitters. Beauty
/// may importance-sample the two lobes for REBLUR, so check the integrated
/// energies instead of depending on the sampler at one particular pixel.
#[test]
fn hybrid_filtered_glass_preserves_both_lobes_and_separate_views() -> Result<()> {
    let ctx = graphics::context()?;
    let device = SamplingDevice::new(&ctx);
    let (atlas, ready) = pbr::Atlas::upload(&ctx, [])?;
    ready.wait()?;
    let mesh = Mesh::with_software_queries(&ctx, &vertices(), QUAD, None)?;
    let chain = LodChain::new(&mesh);
    let instances = [(0, 0.), (1, 1.), (2, -1.)].map(|(material, z)| pbr::Instance {
        geometry: &chain,
        motion_id: 1 + material as u64,
        material,
        model: Mat4::from_scale_rotation_translation(
            Vec3::splat(8.),
            glam::Quat::IDENTITY,
            Vec3::Z * z,
        ),
    });
    let receiver = |rgb| pbr::Material {
        ray_visibility: pbr::RayVisibility::Secondary,
        ..colored(rgb)
    };
    let target = ctx.create_texture(128, 96)?;
    let mut renderer = Renderer::new(&ctx);
    for (roughness, rate, view, expected) in [
        (0., 0.25, ViewMode::Beauty, [1. / 13., 12. / 13.]),
        (0.2, 0.25, ViewMode::Beauty, [1. / 13., 12. / 13.]),
        (0.2, 1., ViewMode::Beauty, [1. / 13., 12. / 13.]),
        (0.2, 0.25, ViewMode::Transmission, [0., 12. / 13.]),
        (0.2, 0.25, ViewMode::Reflections, [1. / 13., 0.]),
    ] {
        let materials = [
            pbr::Material {
                transmission: 1.,
                specular: 1.,
                ior: 1.5,
                roughness,
                ..matte()
            },
            receiver([1., 0., 0.]),
            receiver([0., 0., 1.]),
        ];
        let scene = pbr::Scene {
            atlas: &atlas,
            materials: &materials,
            instances: &instances,
            msaa: Msaa::Off,
            max_error_pixels: 0.,
            max_transparent_layers: 4,
        };
        let cfg = Settings {
            view,
            specular: Denoiser::Nrd,
            reflections: Some(Reflections {
                min_rate: rate,
                ..Reflections::default()
            }),
            ..direct_only()
        };
        for _ in 0..5 {
            renderer
                .render(&scene, &target, View::default(), cfg, &[])?
                .wait()?;
        }
        if std::env::var("TILEINK_REQUIRE_NRD").as_deref() == Ok("1") {
            assert_eq!(renderer.report().unwrap().specular, Denoiser::Nrd);
        }
        let image = device.read_f32(renderer.linear().unwrap())?;
        assert!(image.iter().flatten().all(|x| x.is_finite()));
        let mut mean = [0.; 2];
        for row in &image.as_chunks::<128>().0[32..64] {
            for rgb in &row[40..88] {
                mean[0] += rgb[0] / (32. * 48.);
                mean[1] += rgb[2] / (32. * 48.);
            }
        }
        for (value, want) in mean.into_iter().zip(expected) {
            let tolerance = if want == 0. {
                0.001
            } else if want < 0.5 {
                0.015
            } else {
                0.04
            };
            assert!(
                (value - want).abs() < tolerance,
                "{view:?} roughness={roughness} rate={rate} {mean:?}, expected {expected:?}"
            );
        }
    }
    ctx.check_validation()?;
    Ok(())
}

/// The opaque objects behind a pane have an emission boundary that is
/// absent from the primary G-buffer. Filtering it as part of a noisy
/// reflection smears the edge. Reflection must survive even over black.
#[test]
fn hybrid_straight_sheet_retains_hidden_edges_and_front_reflection() -> Result<()> {
    let ctx = graphics::context()?;
    let dev = SamplingDevice::new(&ctx);
    let (atlas, ready) = pbr::Atlas::upload(&ctx, [])?;
    ready.wait()?;
    let mesh = Mesh::with_software_queries(&ctx, &vertices(), QUAD, None)?;
    let chain = LodChain::new(&mesh);
    let source = |rgb| pbr::Material {
        color: [0., 0., 0., 1.],
        ray_visibility: pbr::RayVisibility::Secondary,
        ..colored(rgb)
    };
    let materials = [
        pbr::Material {
            transmission: 1.,
            roughness: 0.035,
            ior: 1.5,
            specular: 1.,
            ..matte()
        },
        source([0., 0., 1.]),
        source([1., 0., 0.]),
        source([0.; 3]),
    ];
    let instances =
        [(0, 0., 0.), (1, 0., 1.), (2, -8., -1.), (3, 8., -1.)].map(|(material, x, z)| {
            pbr::Instance {
                geometry: &chain,
                motion_id: 1 + material as u64,
                material,
                model: Mat4::from_translation(Vec3::new(x, 0., z))
                    * Mat4::from_scale(Vec3::splat(2.)),
            }
        });
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &materials,
        instances: &instances,
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 4,
    };
    let cfg = Settings {
        indirect: Cascades {
            levels: 1,
            spacing: 0.5,
            capacity: 128,
            ..Default::default()
        },
        specular: Denoiser::Nrd,
        reflections: Some(Reflections {
            screen_steps: 0,
            ..Default::default()
        }),
        ..direct_only()
    };
    let mut renderer = Renderer::new(&ctx);
    let target = ctx.create_texture(128, 96)?;
    for _ in 0..8 {
        renderer
            .render(&scene, &target, View::default(), cfg, &[])?
            .wait()?;
    }
    if std::env::var("TILEINK_REQUIRE_NRD").as_deref() == Ok("1") {
        assert_eq!(renderer.report().unwrap().specular, Denoiser::Nrd);
    }
    let image = dev.read_f32(renderer.linear().unwrap())?;
    assert!(image.iter().flatten().all(|x| x.is_finite()));
    for row in &image.as_chunks::<128>().0[36..60] {
        let (left, right) = (row[63], row[64]);
        assert!(
            (left[0] - 12. / 13.).abs() < 0.025 && right[0] < 0.01,
            "transmitted edge {left:?} -> {right:?}"
        );
        for p in [left, right] {
            assert!((p[2] - 1. / 13.).abs() < 0.012, "reflection {p:?}");
        }
    }
    ctx.check_validation()?;
    Ok(())
}

/// A broad, dark rear surface must not set the filter width of the sharp
/// reflected strip in front of it. Measure contrast away from both edges.
#[test]
fn hybrid_straight_sheet_preserves_a_narrow_reflection_over_matte() -> Result<()> {
    let ctx = graphics::context()?;
    let dev = SamplingDevice::new(&ctx);
    let (atlas, ready) = pbr::Atlas::upload(&ctx, [])?;
    ready.wait()?;
    let mesh = Mesh::with_software_queries(&ctx, &vertices(), QUAD, None)?;
    let chain = LodChain::new(&mesh);
    let materials = [
        pbr::Material {
            transmission: 1.,
            roughness: 0.04,
            ior: 1.5,
            specular: 1.,
            ..matte()
        },
        pbr::Material {
            color: [0.3, 0.3, 0.3, 1.],
            ..matte()
        },
        pbr::Material {
            ray_visibility: pbr::RayVisibility::Secondary,
            ..colored([0., 0., 1.])
        },
    ];
    // With the default camera this stripe covers about six pixels at its
    // reflected distance. A diffuse continuation may also see the light.
    let instances =
        [(0, 0., 2.), (1, -1., 2.), (2, 1., 0.0375)].map(|(material, z, width)| pbr::Instance {
            geometry: &chain,
            motion_id: 1 + material as u64,
            material,
            model: Mat4::from_translation(Vec3::Z * z) * Mat4::from_scale(Vec3::new(width, 2., 1.)),
        });
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &materials,
        instances: &instances,
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 4,
    };
    let cfg = Settings {
        indirect: Cascades {
            levels: 1,
            spacing: 0.5,
            capacity: 128,
            ..Default::default()
        },
        specular: Denoiser::Nrd,
        reflections: Some(Reflections {
            screen_steps: 0,
            ..Default::default()
        }),
        ..direct_only()
    };
    let target = ctx.create_texture(128, 96)?;
    for diffuse in [Denoiser::Off, Denoiser::Nrd] {
        let cfg = Settings { diffuse, ..cfg };
        let mut renderer = Renderer::new(&ctx);
        for _ in 0..16 {
            renderer
                .render(&scene, &target, View::default(), cfg, &[])?
                .wait()?;
        }
        if std::env::var("TILEINK_REQUIRE_NRD").as_deref() == Ok("1") {
            assert_eq!(renderer.report().unwrap().specular, Denoiser::Nrd);
        }
        let image = dev.read_f32(renderer.linear().unwrap())?;
        assert!(image.iter().flatten().all(|x| x.is_finite()));
        let column = |x: usize| {
            image.as_chunks::<128>().0[24..72]
                .iter()
                .map(|r| r[x][2])
                .sum::<f32>()
                / 48.
        };
        let inside = f32::midpoint(column(63), column(64));
        let outside = f32::midpoint(column(54), column(73));
        // At normal incidence the two interfaces reflect 1/13 of the light.
        assert!(
            inside - outside > 0.6 / 13.,
            "reflected strip {inside}, background {outside}, diffuse {diffuse:?}"
        );
    }
    ctx.check_validation()?;
    Ok(())
}

/// The front pane is uniform. Both sides of the color discontinuity
/// behind it have *identical* normals, depth and roughness. Filtering
/// the premultiplied transmission as a single reflection loses this edge.
#[test]
fn hybrid_straight_sheet_keeps_adjacent_diffuse_colors_separate() -> Result<()> {
    let ctx = graphics::context()?;
    let dev = SamplingDevice::new(&ctx);
    let (atlas, ready) = pbr::Atlas::upload(&ctx, [])?;
    ready.wait()?;
    let mesh = Mesh::with_software_queries(&ctx, &vertices(), QUAD, None)?;
    let chain = LodChain::new(&mesh);
    let materials = [
        pbr::Material {
            transmission: 1.,
            roughness: 0.035,
            ior: 1.5,
            specular: 1.,
            ..matte()
        },
        pbr::Material {
            color: [1., 0., 0., 1.],
            ..matte()
        },
        pbr::Material {
            color: [0., 1., 0., 1.],
            ..matte()
        },
    ];
    let instances =
        [(0, 0., 0.), (1, -16., -0.1), (2, 16., -0.1)].map(|(material, x, z)| pbr::Instance {
            geometry: &chain,
            motion_id: material as u64 + 1,
            material,
            model: Mat4::from_translation(Vec3::new(x, 0., z)) * Mat4::from_scale(Vec3::splat(4.)),
        });
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &materials,
        instances: &instances,
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 4,
    };
    let cfg = Settings {
        indirect: Cascades {
            levels: 1,
            spacing: 1.,
            capacity: 128,
            ..Default::default()
        },
        environment: [1.; 3],
        diffuse: Denoiser::Nrd,
        specular: Denoiser::Nrd,
        reflections: Some(Reflections {
            screen_steps: 0,
            transmission_layers: 2,
            ..Default::default()
        }),
        ..direct_only()
    };
    let mut renderer = Renderer::new(&ctx);
    let target = ctx.create_texture(128, 96)?;
    for _ in 0..16 {
        renderer
            .render(&scene, &target, View::default(), cfg, &[])?
            .wait()?;
    }
    let report = renderer.report().unwrap();
    if std::env::var("TILEINK_REQUIRE_NRD").as_deref() == Ok("1") {
        assert_eq!(
            (report.diffuse, report.specular),
            (Denoiser::Nrd, Denoiser::Nrd)
        );
    }
    let image = dev.read_f32(renderer.linear().unwrap())?;
    assert!(image.iter().flatten().all(|c| c.is_finite()));
    if report.diffuse == Denoiser::Nrd && report.specular == Denoiser::Nrd {
        for (x, channel) in [(63usize, 0usize), (64, 1)] {
            let mut contrast = 0.;
            let mut spill = 0.;
            for row in &image.as_chunks::<128>().0[24..72] {
                let c = row[x];
                // Remove the achromatic primary Fresnel reflection.
                contrast += c[channel] - c[2];
                spill += (c[1 - channel] - c[2]).abs();
            }
            contrast /= 48.;
            spill /= 48.;
            assert!(
                (0.55..1.1).contains(&contrast) && spill < 0.03,
                "column {x}: contrast {contrast}, spill {spill}"
            );
        }
    }
    ctx.check_validation()?;
    Ok(())
}

fn fog_slab(ctx: &NativeContext) -> Result<Mesh> {
    // Wide extent approximates an infinite slab to many free paths.
    let plane = vertices().map(|mut v| {
        v.position[0] *= 8.;
        v.position[1] *= 8.;
        v
    });
    let mut box_vertices = plane.to_vec();
    box_vertices.extend(plane.map(|mut v| {
        v.position[2] = -1.;
        v.normal[2] = -1.;
        v
    }));
    Ok(Mesh::with_software_queries(
        ctx,
        &box_vertices,
        &[0, 1, 2, 2, 3, 0, 4, 6, 5, 6, 4, 7],
        None,
    )?)
}

#[test]
fn hybrid_narrow_spot_keeps_the_scattering_interval() -> Result<()> {
    let ctx = graphics::context()?;
    let dev = SamplingDevice::new(&ctx);
    let (atlas, ready) = pbr::Atlas::upload(&ctx, [])?;
    ready.wait()?;
    let mesh = fog_slab(&ctx)?;
    let lod = LodChain::new(&mesh);
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &[pbr::Material {
            roughness: 0.,
            transmission: 1.,
            ior: 1.,
            thickness: 1.,
            scatter_distance: 1.,
            scatter_color: [1.; 3],
            ..matte()
        }],
        instances: &[pbr::Instance {
            geometry: &lod,
            motion_id: 1,
            material: 0,
            model: Mat4::IDENTITY,
        }],
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 4,
    };
    let (inner, outer) = (0.018_f32, 0.03_f32);
    let light = Light::new(
        LightKind::Spot {
            position: [-1., 0., -0.5],
            direction: [1., 0., 0.],
            inner_angle: inner,
            outer_angle: outer,
        },
        [std::f32::consts::PI; 3],
    );
    // Integrate the actual spotlight ramp along the center ray. The
    // source is one unit off axis, centered at half the slab depth.
    let dz = 2. * outer.tan() / 2048.;
    let expected: f32 = (0..2048)
        .map(|i| {
            let z = dz * (i as f32 + 0.5) - outer.tan();
            let r = (1. + z * z).sqrt();
            let t = ((1. / r - outer.cos()) / (inner.cos() - outer.cos())).clamp(0., 1.);
            0.25 * t * t * (-0.5 - z - r).exp() * dz / (r * r)
        })
        .sum();
    let target = ctx.create_texture(25, 25)?;
    for mode in modes(&dev) {
        let mut renderer = Renderer::new(&ctx);
        let settings = Settings {
            intersection: mode,
            reflections: Some(Reflections {
                screen_steps: 0,
                ..Default::default()
            }),
            environment: [0.; 3],
            ..direct_only()
        };
        let view = View {
            vertical_fov: 0.0002,
            ..View::default()
        };
        renderer
            .render(&scene, &target, view, settings, &[light])?
            .wait()?;
        let image = dev.read_f32(renderer.linear().unwrap())?;
        let mse = image
            .iter()
            .map(|p| (p[0] / expected - 1.).powi(2))
            .sum::<f32>()
            / image.len() as f32;
        assert!(
            mse.sqrt() < 0.12,
            "{mode:?} error {}, expected {expected}",
            mse.sqrt()
        );

        // Turn the cone away. A strictly positive angular floor still
        // illuminates the full slab, even though no ray reaches the cone.
        for floor in [0., 0.25] {
            let mut away = light;
            away.kind = LightKind::Spot {
                position: [-1., 0., -0.5],
                direction: [-1., 0., 0.],
                inner_angle: inner,
                outer_angle: outer,
            };
            away.smooth_spot = Some([0.1, floor]);
            renderer
                .render(&scene, &target, view, settings, &[away])?
                .wait()?;
            let image = dev.read_f32(renderer.linear().unwrap())?;
            let mean = image.iter().map(|p| p[0]).sum::<f32>() / image.len() as f32;
            if floor == 0. {
                assert!(mean.abs() < 1e-6, "{mode:?} {mean}");
            } else {
                // Path lengths never exceed 1 + sqrt(1.25).
                assert!(mean > 0.005, "{mode:?} {mean}");
            }
        }
    }
    ctx.check_validation()?;
    Ok(())
}

/// Parallel planes filled with a unit-extinction fog. At normal incidence
/// each scatter point has a total light + camera distance of one metre.
/// This gives L = albedo * exp(-1) / 4 for the back light of intensity pi
/// (PBRT, D82). Check before all denoisers and reconstruction.
#[test]
fn hybrid_volume_receives_direct_light_between_interfaces() -> Result<()> {
    let ctx = graphics::context()?;
    let dev = SamplingDevice::new(&ctx);
    let (atlas, ready) = pbr::Atlas::upload(&ctx, [])?;
    ready.wait()?;
    let slab = fog_slab(&ctx)?;
    let wall = Mesh::with_software_queries(&ctx, &vertices(), QUAD, None)?;
    let a = LodChain::new(&slab);
    let b = LodChain::new(&wall);
    let objects = [
        pbr::Instance {
            geometry: &a,
            motion_id: 1,
            material: 0,
            model: Mat4::IDENTITY,
        },
        pbr::Instance {
            geometry: &b,
            motion_id: 2,
            material: 1,
            model: Mat4::from_translation(-Vec3::Z * 1.5),
        },
    ];
    let light = Light::new(
        LightKind::Directional {
            direction: [0., 0., 1.],
        },
        [std::f32::consts::PI; 3],
    );
    let target = ctx.create_texture(25, 25)?;
    let albedo = [0.8, 0.4, 0.2];
    for mode in modes(&dev) {
        let mut renderer = Renderer::new(&ctx);
        let cfg = Settings {
            intersection: mode,
            reflections: Some(Reflections {
                screen_steps: 0,
                ..Default::default()
            }),
            environment: [0.; 3],
            ..direct_only()
        };
        let mut sample = |color, blocked, order: u32| -> Result<[f32; 4]> {
            let materials = [
                pbr::Material {
                    roughness: 0.,
                    transmission: 1.,
                    ior: 1.,
                    thickness: 1.,
                    scatter_distance: 1.,
                    scatter_color: color,
                    ..matte()
                },
                pbr::Material {
                    color: [0., 0., 0., 1.],
                    ..matte()
                },
            ];
            let scene = pbr::Scene {
                atlas: &atlas,
                materials: &materials,
                instances: &objects[..if blocked { 2 } else { 1 }],
                msaa: Msaa::Off,
                max_error_pixels: 0.,
                max_transparent_layers: 4,
            };
            let mut settings = cfg;
            if order > 0 {
                settings.indirect.levels = 1;
                // One surface event to enter the medium, then order collisions.
                settings.reflections.as_mut().unwrap().max_optical_bounces =
                    std::num::NonZeroU32::new(1 + order);
            }
            let view = View {
                vertical_fov: 0.02,
                ..View::default()
            };
            renderer
                .render(&scene, &target, view, settings, &[light])?
                .wait()?;
            let image = dev.read_f32(renderer.linear().unwrap())?;
            if order == 0 {
                return Ok(image[12 * 25 + 12]);
            }
            Ok(std::array::from_fn(|k| {
                image.iter().map(|p| p[k]).sum::<f32>() / image.len() as f32
            }))
        };
        let lit = sample(albedo, false, 0)?;
        let occluded = sample(albedo, true, 0)?;
        let dark = sample([0.; 3], false, 0)?;
        let single = sample(albedo, false, 1)?;
        let double = sample(albedo, false, 2)?;
        for c in 0..3 {
            let expected = 0.25 * albedo[c] * (-1.0f32).exp();
            assert!(
                (lit[c] - expected).abs() < 0.001,
                "{mode:?} {lit:?} vs {expected}"
            );
            // For two isotropic collisions separated by depth z, integrate
            // both directions of the phase ray. The integral of
            // exp(-1) * (1-z) * cosh(z) * E1(z) / 4 for z in [0,1] is
            // 0.05811658. Each scattering supplies one albedo factor.
            let extra = 0.058_116_58 * albedo[c].powi(2);
            assert!((single[c] - expected).abs() < 0.001, "{mode:?} {single:?}");
            assert!(
                (double[c] - single[c] - extra).abs() < 0.06 * extra,
                "{mode:?} {double:?} vs {single:?} + {extra}"
            );
            assert!(
                occluded[c].abs() < 1e-5 && dark[c].abs() < 1e-5,
                "{mode:?} {occluded:?} {dark:?}"
            );
        }
    }
    ctx.check_validation()?;
    Ok(())
}

/// Light can reach the diffuse panel from the sky only after crossing
/// the same thin pane in both directions. The primary reflection is white,
/// so subtracting red isolates the green light seen through the pane.
#[test]
fn hybrid_window_lights_hidden_receivers_within_the_layer_budget() -> Result<()> {
    let ctx = graphics::context()?;
    let dev = SamplingDevice::new(&ctx);
    let (atlas, ready) = pbr::Atlas::upload(&ctx, [])?;
    ready.wait()?;
    let mesh = Mesh::with_software_queries(&ctx, &vertices(), QUAD, None)?;
    let chain = LodChain::new(&mesh);
    let instances = [(0, 0.), (1, -0.1)].map(|(material, z)| pbr::Instance {
        geometry: &chain,
        motion_id: 1 + material as u64,
        material,
        model: Mat4::from_translation(Vec3::Z * z) * Mat4::from_scale(Vec3::splat(16.)),
    });
    let materials = [
        pbr::Material {
            transmission: 1.,
            roughness: 0.,
            ior: 1.5,
            specular: 1.,
            ..matte()
        },
        pbr::Material {
            color: [0., 1., 0., 1.],
            ..matte()
        },
    ];
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &materials,
        instances: &instances,
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 4,
    };
    let mut renderer = Renderer::new(&ctx);
    let target = ctx.create_texture(131, 97)?;
    let mut sample = |layers| -> Result<(Denoiser, f32)> {
        let mut cfg = Settings {
            indirect: Cascades {
                levels: 1,
                spacing: 1.,
                capacity: 128,
                ..Default::default()
            },
            environment: [1.; 3],
            specular: Denoiser::Nrd,
            reflections: Some(Reflections {
                screen_steps: 0,
                transmission_layers: layers,
                ..Default::default()
            }),
            ..direct_only()
        };
        cfg.filters.nrd.common.split_screen = 1.;
        renderer
            .render(&scene, &target, View::default(), cfg, &[])?
            .wait()?;
        let image = dev.read_f32(renderer.linear().unwrap())?;
        assert!(image.iter().flatten().all(|x| x.is_finite()));
        let value = image.iter().map(|p| p[1] - p[0]).sum::<f32>() / image.len() as f32;
        Ok((renderer.report().unwrap().specular, value))
    };
    let (_, single) = sample(1)?;
    let (filter, through) = sample(2)?;
    if std::env::var("TILEINK_REQUIRE_NRD_CONTROLS").as_deref() == Ok("1") {
        assert_eq!(filter, Denoiser::Nrd);
    }
    if filter == Denoiser::Nrd {
        assert!(
            single.abs() < 0.04 && (0.55..1.).contains(&through),
            "one pane crossing {single}, two {through}"
        );
    }
    ctx.check_validation()?;
    Ok(())
}

/// A direct-light connection from the rear panel crosses the camera pane.
/// Both crossings must tint the light, and an unrelated blocker still casts
/// a shadow. Compare with the same receiver seen without glass.
#[test]
fn hybrid_rear_direct_light_crosses_each_thin_sheet() -> Result<()> {
    let ctx = graphics::context()?;
    let dev = SamplingDevice::new(&ctx);
    let (atlas, ready) = pbr::Atlas::upload(&ctx, [])?;
    ready.wait()?;
    let mesh = Mesh::with_software_queries(&ctx, &vertices(), QUAD, None)?;
    let chain = LodChain::new(&mesh);
    let materials = [
        pbr::Material {
            color: [1., 0.5, 1., 1.],
            transmission: 1.,
            roughness: 0.,
            ior: 1.5,
            ..matte()
        },
        pbr::Material {
            color: [0., 1., 0., 1.],
            ..matte()
        },
        pbr::Material {
            color: [0., 0., 0., 1.],
            ..matte()
        },
    ];
    let place = |material, translation, width: f32| pbr::Instance {
        geometry: &chain,
        motion_id: material as u64 + 1,
        material,
        model: Mat4::from_translation(translation) * Mat4::from_scale(Vec3::splat(width / 8.)),
    };
    let pane = place(0, Vec3::ZERO, 16.);
    let panel = place(1, Vec3::new(0., 0., -0.6), 16.);
    let blocker = place(2, Vec3::new(0.31, 0., 0.35), 0.22);
    let rear = pbr::Instance {
        motion_id: 4,
        ..place(0, Vec3::new(0., 0., -0.25), 16.)
    };
    let instances = [panel, pane, rear, blocker];
    let light = Light::new(
        LightKind::Point {
            position: [0.45, 0., 0.8],
        },
        [0.5; 3],
    );
    // The two half-power points give the same irradiance whether we connect
    // both explicitly or sample one with its probability correction [H20].
    let lights = [light, light];
    let mut renderer = Renderer::new(&ctx);
    let target = ctx.create_texture(96, 64)?;
    let mut settings = Settings {
        environment: [0.; 3],
        indirect: Cascades {
            levels: 1,
            ..Default::default()
        },
        reflections: Some(Reflections {
            screen_steps: 0,
            min_rate: 1.,
            transmission_layers: 2,
            ..Default::default()
        }),
        ..direct_only()
    };
    settings.direct.key = KeyLight::None;
    settings.filters.nrd.common.split_screen = 1.;
    let require_nrd = std::env::var("TILEINK_REQUIRE_NRD_CONTROLS").as_deref() == Ok("1");
    // Split optical dispatches have a distinct compute consumer when
    // NRD is absent. Exercise it even on hosts with the bridge installed.
    let mut routes: Vec<_> = modes(&dev)
        .into_iter()
        .map(|mode| (mode, Denoiser::Nrd))
        .collect();
    if dev.supports_ray_queries() {
        routes.push((Intersection::Hardware, Denoiser::Spatial));
    }
    for (intersection, requested) in routes {
        settings.diffuse = requested;
        settings.specular = requested;
        let active = |filter| filter == requested || (!require_nrd && filter == Denoiser::Spatial);
        settings.intersection = intersection;
        let mut sample = |items: &[pbr::Instance<'_>], candidates: u32| -> Result<f32> {
            settings.direct.candidates = candidates;
            let scene = pbr::Scene {
                atlas: &atlas,
                materials: &materials,
                instances: items,
                msaa: Msaa::Off,
                max_error_pixels: 0.,
                max_transparent_layers: 2,
            };
            renderer.reset();
            renderer
                .render(&scene, &target, View::default(), settings, &lights)?
                .wait()?;
            let report = renderer.report().unwrap();
            assert!(active(report.specular), "{report:?}");
            if candidates == 1 {
                assert!(active(report.diffuse), "{report:?}");
            } else {
                assert_eq!(report.diffuse, Denoiser::Off, "{report:?}");
            }
            let image = dev.read_f32(renderer.linear().unwrap())?;
            let green = image[32 * 96 + 48];
            Ok(green[1] - green[0])
        };
        // Only the sampled route needs a diffuse filter. Always check the
        // transport, including when the optional NRD runtime is absent.
        for candidates in [2, 1] {
            let uncovered = sample(&instances[..1], candidates)?;
            let transmitted = sample(&instances[..2], candidates)?;
            let twice = sample(&instances[..3], candidates)?;
            let occluded = sample(&instances, candidates)?;
            // At normal incidence (0.5 * (1 - 0.04) / (1 + 0.04))^2 ≈ 0.213.
            let ratio = transmitted / uncovered;
            // Both camera and shadow segments traverse the second sheet.
            assert!(
                (twice / uncovered - ratio.powi(2)).abs() < 0.006,
                "{intersection:?}, {requested:?}, candidates={candidates}: uncovered {uncovered}, one {transmitted}, two {twice}"
            );
            assert!(
                uncovered > 0.05
                    && (0.17..0.25).contains(&ratio)
                    && occluded.abs() < 0.03 * uncovered,
                "{intersection:?}, {requested:?}, candidates={candidates}: uncovered {uncovered}, through {transmitted}, blocked {occluded}, ratio {ratio}"
            );
        }
    }
    ctx.check_validation()?;
    Ok(())
}

/// Combining disjoint fixtures into one material mesh must not starve the
/// nearest fixture at a receiver visible through glass.
#[test]
fn hybrid_rear_receiver_samples_a_compact_part_of_a_mesh_light() -> Result<()> {
    let Some((ctx, dev)) = device()? else {
        return Ok(());
    };
    let (atlas, ready) = pbr::Atlas::upload(&ctx, [])?;
    ready.wait()?;
    let quad = Mesh::new(&ctx, &vertices(), QUAD)?;
    let panel_geometry = LodChain::new(&quad);
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    for block in 0..9 {
        let (center, width) = if block == 0 {
            (Vec3::new(0.38, 0., -0.2), 0.12)
        } else {
            (Vec3::new(12. * block as f32, 8., -0.2), 0.8)
        };
        let step = width / 8.;
        for j in 0..8 {
            for i in 0..8 {
                let corner = center
                    + Vec3::new(
                        step * i as f32 - width * 0.5,
                        step * j as f32 - width * 0.5,
                        0.,
                    );
                let first = vertices.len() as u32;
                for offset in [Vec3::ZERO, Vec3::X, Vec3::X + Vec3::Y, Vec3::Y] {
                    vertices.push(Vertex {
                        position: (corner + step * offset).to_array(),
                        normal: [0., 0., -1.],
                        uv: [0.; 2],
                    });
                }
                indices.extend([0, 2, 1, 2, 0, 3].map(|i| i + first));
            }
        }
    }
    let mesh = Mesh::new(&ctx, &vertices, &indices)?;
    let lights = LodChain::new(&mesh);
    let materials = [
        pbr::Material {
            transmission: 1.,
            roughness: 0.,
            ior: 1.5,
            ..matte()
        },
        matte(),
        pbr::Material {
            color: [0., 0., 0., 1.],
            emissive: [0., 0., 1.],
            emissive_strength: 16.,
            ray_visibility: pbr::RayVisibility::Secondary,
            ..matte()
        },
    ];
    let instances = [
        pbr::Instance {
            geometry: &panel_geometry,
            motion_id: 1,
            material: 0,
            model: Mat4::IDENTITY,
        },
        pbr::Instance {
            geometry: &panel_geometry,
            motion_id: 2,
            material: 1,
            model: Mat4::from_translation(Vec3::new(0., 0., -0.6)),
        },
        pbr::Instance {
            geometry: &lights,
            motion_id: 3,
            material: 2,
            model: Mat4::IDENTITY,
        },
    ];
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &materials,
        instances: &instances,
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 2,
    };
    let mut renderer = Renderer::new(&ctx);
    let sky = std::array::from_fn::<_, 32, _>(|i| [0.0001 + 0.0001 * (i % 2) as f32; 3]);
    renderer.set_environment(Some(GpuEnvironment::from_latlong(&dev, [8, 4], &sky)?))?;
    let target = ctx.create_texture(256, 256)?;
    let mut settings = Settings {
        intersection: Intersection::Hardware,
        indirect: Cascades {
            levels: 1,
            ..Default::default()
        },
        reflections: Some(Reflections {
            screen_steps: 0,
            min_rate: 1.,
            ..Default::default()
        }),
        specular: Denoiser::Nrd,
        diffuse: Denoiser::Nrd,
        ..direct_only()
    };
    settings.direct.key = KeyLight::None;
    settings.filters.nrd.common.split_screen = 1.;
    let expected = 16. * 0.12_f64.powi(2) * 0.4_f64.powi(2) * (0.96 / 1.04)
        / (std::f64::consts::PI * (0.38_f64.powi(2) + 0.4_f64.powi(2)).powi(2));
    let mut sum = 0.;
    let mut sum_sq = 0.;
    for _ in 0..12 {
        renderer
            .render(&scene, &target, View::default(), settings, &[])?
            .wait()?;
        let report = renderer.report().unwrap();
        if report.specular != Denoiser::Nrd || report.diffuse != Denoiser::Nrd {
            assert_ne!(
                std::env::var("TILEINK_REQUIRE_NRD_CONTROLS").as_deref(),
                Ok("1")
            );
            return Ok(());
        }
        let pixels = dev.read_f32(renderer.linear().unwrap())?;
        for row in &pixels.as_chunks::<256>().0[124..132] {
            for p in &row[124..132] {
                let blue = f64::from(p[2] - p[0]);
                sum += blue;
                sum_sq += blue * blue;
            }
        }
    }
    let samples = 12. * 64.;
    let mean = sum / samples;
    let rms = (sum_sq / samples).sqrt();
    assert!(
        (0.65 * expected..1.35 * expected).contains(&mean) && rms < 2.5 * expected,
        "merged emitter mean {mean}, RMS {rms}, estimated analytic response {expected}"
    );
    ctx.check_validation()?;
    Ok(())
}

/// A small dark dielectric is seen only in a tinted mirror. The sun
/// illuminates the white wall behind the mirror, not the dielectric.
/// The specular path is achromatic before the mirror tint. Green excess
/// therefore measures diffuse light from the wall, not a brighter exposure.
#[test]
fn hybrid_sharp_mirror_lights_both_lobes_of_the_reflected_surface() -> Result<()> {
    let ctx = graphics::context()?;
    let dev = SamplingDevice::new(&ctx);
    let (atlas, ready) = pbr::Atlas::upload(&ctx, [])?;
    ready.wait()?;
    let mesh = Mesh::with_software_queries(&ctx, &vertices(), QUAD, None)?;
    let chain = LodChain::new(&mesh);
    let materials = [
        pbr::Material {
            color: [0.5, 1., 1., 1.],
            metallic: 1.,
            roughness: 0.,
            ray_visibility: pbr::RayVisibility::CameraOnly,
            ..matte()
        },
        pbr::Material {
            color: [0., 0.05, 0., 1.],
            specular: 1.,
            ior: 1.5,
            roughness: 0.2,
            ray_visibility: pbr::RayVisibility::Secondary,
            ..matte()
        },
        matte(),
    ];
    let instances =
        [(0, 0., 2.), (1, 1., 0.25), (2, -2., 7.)].map(|(material, z, scale)| pbr::Instance {
            geometry: &chain,
            motion_id: 1 + material as u64,
            material,
            model: Mat4::from_translation(Vec3::Z * z) * Mat4::from_scale(Vec3::splat(scale)),
        });
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &materials,
        instances: &instances,
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    // Unit diffuse radiance on the white wall at a 60 degree sun angle.
    let lights = [Light::new(
        LightKind::Directional {
            direction: [0.75_f32.sqrt(), 0., -0.5],
        },
        [std::f32::consts::TAU; 3],
    )];
    let target = ctx.create_texture(96, 80)?;
    for intersection in modes(&dev) {
        let mut renderer = Renderer::new(&ctx);
        let cfg = Settings {
            intersection,
            indirect: Cascades {
                levels: 1,
                spacing: 0.25,
                capacity: 1024,
                ..Default::default()
            },
            specular: Denoiser::Nrd,
            diffuse: Denoiser::Nrd,
            reflections: Some(Reflections {
                screen_steps: 0,
                ..Default::default()
            }),
            // Include a dim, finite sky. With just one delta light the renderer
            // correctly bypasses diffuse denoising, even when requested.
            environment: [0.02; 3],
            ..direct_only()
        };
        for _ in 0..16 {
            renderer
                .render(&scene, &target, View::default(), cfg, &lights)?
                .wait()?;
        }
        let report = renderer.report().unwrap();
        if std::env::var("TILEINK_REQUIRE_NRD").as_deref() == Ok("1") {
            assert_eq!(
                (report.diffuse, report.specular),
                (Denoiser::Nrd, Denoiser::Nrd)
            );
        }
        if report.diffuse != Denoiser::Nrd || report.specular != Denoiser::Nrd {
            continue;
        }
        let image = dev.read_f32(renderer.linear().unwrap())?;
        let mut mean = Vec3::ZERO;
        for row in &image.as_chunks::<96>().0[32..48] {
            for pixel in &row[40..56] {
                mean += Vec3::new(pixel[0], pixel[1], pixel[2]);
            }
        }
        mean /= 256.;
        assert!(
            (0.02..0.07).contains(&mean.z) && (0.35..0.65).contains(&(mean.x / mean.z)),
            "{intersection:?} reflected specular and mirror tint {mean:?}"
        );
        assert!(
            (0.02..0.075).contains(&(mean.y - mean.z)),
            "{intersection:?} missing reflected diffuse {mean:?}"
        );
    }
    ctx.check_validation()?;
    Ok(())
}

/// The nearby emitter subtends almost half the hemisphere of a white
/// Lambertian receiver. Area draws would return rare, very bright spikes.
/// Here a single conditional draw cannot exceed unit radiance (D86).
#[test]
fn hybrid_near_mesh_connection_preserves_projected_solid_angle() -> Result<()> {
    let ctx = graphics::context()?;
    let dev = SamplingDevice::new(&ctx);
    let (atlas, ready) = pbr::Atlas::upload(&ctx, [])?;
    ready.wait()?;
    let mesh = Mesh::with_software_queries(&ctx, &vertices(), QUAD, None)?;
    let chain = LodChain::new(&mesh);
    let tri = [[0.001, -10., 0.95], [10., 0., 0.95], [0.001, 10., 0.95]].map(|position| Vertex {
        position,
        normal: [0., 0., 1.],
        uv: [0., 0.],
    });
    let light = Mesh::with_software_queries(&ctx, &tri, &[0, 1, 2], None)?;
    let lamp = LodChain::new(&light);
    let hidden = pbr::RayVisibility::Secondary;
    let materials = [
        pbr::Material {
            roughness: 0.,
            metallic: 1.,
            ray_visibility: pbr::RayVisibility::CameraOnly,
            ..matte()
        },
        pbr::Material {
            ray_visibility: hidden,
            ..matte()
        },
        pbr::Material {
            color: [0., 0., 0., 1.],
            emissive: [1.; 3],
            emissive_strength: 1.,
            ray_visibility: hidden,
            ..matte()
        },
    ];
    let instances = [0, 1, 2].map(|material| pbr::Instance {
        geometry: if material == 2 { &lamp } else { &chain },
        motion_id: material as u64 + 1,
        material,
        model: if material == 1 {
            Mat4::from_translation(Vec3::Z)
        } else {
            Mat4::IDENTITY
        },
    });
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &materials,
        instances: &instances,
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    let view = View {
        vertical_fov: 0.0001,
        ..View::default()
    };
    let mut renderer = Renderer::new(&ctx);
    let target = ctx.create_texture(64, 64)?;
    for intersection in modes(&dev) {
        let cfg = Settings {
            intersection,
            view: ViewMode::Reflections,
            reflections: Some(Reflections {
                screen_steps: 0,
                min_rate: 1.,
                ..Default::default()
            }),
            ..direct_only()
        };
        renderer.render(&scene, &target, view, cfg, &[])?.wait()?;
        let data = dev.read_f32(renderer.linear().unwrap())?;
        let mean = data.iter().map(|p| p[0]).sum::<f32>() / data.len() as f32;
        let max = data.iter().map(|p| p[0]).fold(0., f32::max);
        // An infinite half-plane would return 0.5. Its near edge is offset
        // by 2% of the lamp distance, with finite stratification error.
        assert!(
            (0.46..0.52).contains(&mean) && max <= 1.001,
            "{intersection:?} mean {mean} max {max}"
        );
    }
    ctx.check_validation()?;
    Ok(())
}

/// A small mesh lamp can illuminate a surface that is visible only in a
/// mirror. A bright distant fixture outside that surface's hemisphere
/// stress the global proposal, without changing the correct blue response.
#[test]
fn hybrid_mirror_resolves_a_nearby_mesh_light() -> Result<()> {
    let Some((ctx, device)) = device()? else {
        return Ok(());
    };
    let (atlas, ready) = pbr::Atlas::upload(&ctx, [])?;
    ready.wait()?;
    let mesh = Mesh::with_software_queries(&ctx, &vertices(), QUAD, None)?;
    let chain = LodChain::new(&mesh);
    let hidden = pbr::RayVisibility::Secondary;
    let materials = [
        pbr::Material {
            roughness: 0.,
            metallic: 1.,
            ray_visibility: pbr::RayVisibility::CameraOnly,
            ..matte()
        },
        pbr::Material {
            ray_visibility: hidden,
            ..matte()
        },
        pbr::Material {
            color: [0., 0., 0., 1.],
            emissive: [0., 0., 1.],
            emissive_strength: 96.,
            ray_visibility: hidden,
            ..matte()
        },
        pbr::Material {
            color: [0., 0., 0., 1.],
            ray_visibility: hidden,
            ..matte()
        },
    ];
    let place = |material, x, z, width| pbr::Instance {
        geometry: &chain,
        motion_id: material as u64 + 1,
        material,
        model: Mat4::from_translation(Vec3::new(x, 0., z))
            * Mat4::from_scale(Vec3::new(width, width, 1.) / 8.),
    };
    let mut instances = vec![
        place(0, 0., 0., 8.),
        place(1, 0., 1., 8.),
        place(2, 0.48, 0.7, 0.028),
    ];
    let lamps = [Light::new(
        LightKind::Point {
            position: [0., 0., 12.],
        },
        [64., 0., 0.],
    )];
    let mut renderer = Renderer::new(&ctx);
    renderer.set_environment(Some(GpuEnvironment::from_latlong(
        &device,
        [8, 4],
        &[[0.001; 3]; 32],
    )?))?;
    let target = ctx.create_texture(256, 256)?;
    let mut settings = Settings {
        intersection: Intersection::Hardware,
        indirect: Cascades {
            levels: 1,
            spacing: 0.02,
            capacity: 16384,
            ..Default::default()
        },
        reflections: Some(Reflections {
            screen_steps: 0,
            min_rate: 1.,
            ..Default::default()
        }),
        specular: Denoiser::Nrd,
        diffuse: Denoiser::Nrd,
        ..direct_only()
    };
    settings.direct.key = KeyLight::None;
    // Read the lighting estimates without the SDK's spatial/temporal blur.
    settings.filters.nrd.common.split_screen = 1.;
    let mut sample = |items: &[pbr::Instance<'_>]| -> Result<Option<(f64, f64)>> {
        let scene = pbr::Scene {
            atlas: &atlas,
            materials: &materials,
            instances: items,
            msaa: Msaa::Off,
            max_error_pixels: 0.,
            max_transparent_layers: 1,
        };
        renderer.reset();
        let mut mean = 0.;
        let mut sum_sq = 0.;
        let y0 = 124;
        let x0 = 124;
        for _ in 0..16 {
            renderer
                .render(&scene, &target, View::default(), settings, &lamps)?
                .wait()?;
            let report = renderer.report().unwrap();
            if report.specular != Denoiser::Nrd || report.diffuse != Denoiser::Nrd {
                assert_ne!(
                    std::env::var("TILEINK_REQUIRE_NRD_CONTROLS").as_deref(),
                    Ok("1")
                );
                return Ok(None);
            }
            let pixels = device.read_f32(renderer.linear().unwrap())?;
            for row in &pixels.as_chunks::<256>().0[y0..y0 + 8] {
                for p in &row[x0..x0 + 8] {
                    let blue = f64::from(p[2] - p[1]);
                    mean += blue;
                    sum_sq += blue * blue;
                }
            }
        }
        let count = 16. * 8. * 8.;
        Ok(Some((mean / count, (sum_sq / count).sqrt())))
    };
    let Some((unblocked, rms)) = sample(&instances)? else {
        return Ok(());
    };
    instances.push(place(3, 0.24, 0.85, 0.22));
    let (occluded, _) = sample(&instances)?.unwrap();
    // E times the cosine-weighted solid angle of the small emitter.
    let dz = 0.3_f64;
    let r2 = dz.powi(2) + 0.48_f64.powi(2);
    let diffuse = 96. * 0.028_f64.powi(2) * dz.powi(2) / (std::f64::consts::PI * r2.powi(2));
    assert!(
        (0.75 * diffuse..1.25 * diffuse).contains(&unblocked)
            && rms < 2. * diffuse
            && occluded.abs() < 0.15 * diffuse,
        "mesh-light mean {unblocked}, RMS {rms}, blocked {occluded}, expected {diffuse}"
    );
    ctx.check_validation()?;
    Ok(())
}

/// A camera-only mirror sees white rough metal. An emitter covering the
/// outgoing hemisphere is sampled by both light and BSDF draws. Count it
/// once on both query paths, before any filtering or display transform [H24, H25].
#[test]
fn hybrid_secondary_reflection_counts_one_white_furnace() -> Result<()> {
    let ctx = graphics::context()?;
    let dev = SamplingDevice::new(&ctx);
    let (atlas, ready) = pbr::Atlas::upload(&ctx, [])?;
    ready.wait()?;
    let mesh = Mesh::with_software_queries(&ctx, &vertices(), QUAD, None)?;
    let chain = LodChain::new(&mesh);
    let target = ctx.create_texture(129, 129)?;
    let view = View {
        vertical_fov: 0.005,
        ..View::default()
    };
    let mirror = pbr::Material {
        metallic: 1.,
        roughness: 0.,
        ray_visibility: pbr::RayVisibility::CameraOnly,
        ..matte()
    };
    let rough = pbr::Material {
        roughness: 0.35,
        ray_visibility: pbr::RayVisibility::Secondary,
        ..mirror.clone()
    };
    // Normal incidence. Integrate the masking of reflected GGX directions
    // in slope CDF space. Slopes above one reflect below the surface.
    let a2 = rough.roughness.powi(4);
    let expected = |sky: bool| {
        (0..1024)
            .map(|i| {
                let u = (i as f32 + 0.5) / 1024.;
                let slope2 = a2 * u / (1. - u);
                let z = ((1. - slope2) / (1. + slope2)).max(0.);
                // The panel extends four units from center, two units down the
                // reflected ray's axis. Integrate the fraction of the azimuth
                // circle that still fits in the square at this zenith angle.
                let radius = 2. * (1. - z * z).sqrt() / z.max(f32::MIN_POSITIVE);
                let coverage = if sky || radius <= 4. {
                    1.
                } else {
                    (1. - 4. * (4. / radius).acos() / std::f32::consts::PI).max(0.)
                };
                coverage * 2. * z / (z + (z * z * (1. - a2) + a2).sqrt())
            })
            .sum::<f32>()
            / 1024.
    };
    let items = [(0, 0.), (1, 1.), (2, -1.)].map(|(material, z)| pbr::Instance {
        geometry: &chain,
        material,
        motion_id: material as u64 + 1,
        model: Mat4::from_translation(Vec3::Z * z),
    });
    let mut renderer = Renderer::new(&ctx);
    for intersection in modes(&dev) {
        for sky in [true, false] {
            let expected = expected(sky);
            let source = pbr::Material {
                color: [0., 0., 0., 1.],
                ray_visibility: pbr::RayVisibility::Secondary,
                exclude_from_nee: false,
                ..colored([1.; 3])
            };
            let scene = pbr::Scene {
                atlas: &atlas,
                materials: &[mirror.clone(), rough.clone(), source],
                instances: if sky { &items[..2] } else { &items },
                msaa: Msaa::Off,
                max_error_pixels: 0.,
                max_transparent_layers: 1,
            };
            let settings = Settings {
                intersection,
                environment: if sky { [1.; 3] } else { [0.; 3] },
                view: ViewMode::Reflections,
                reflections: Some(Reflections {
                    screen_steps: 0,
                    min_rate: 1.,
                    ..Default::default()
                }),
                ..direct_only()
            };
            renderer.reset();
            renderer
                .render(&scene, &target, view, settings, &[])?
                .wait()?;
            let pixels = dev.read_f32(renderer.linear().unwrap())?;
            let mean = pixels.iter().map(|p| p[0]).sum::<f32>() / pixels.len() as f32;
            assert!(
                (mean - expected).abs() < 0.02,
                "{intersection:?}, sky={sky}, mean {mean} vs {expected}"
            );
        }
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn hybrid_sharp_mirror_sees_a_source_via_a_second_glossy_surface() -> Result<()> {
    let ctx = graphics::context()?;
    let dev = SamplingDevice::new(&ctx);
    let (atlas, ready) = pbr::Atlas::upload(&ctx, [])?;
    ready.wait()?;
    let mesh = Mesh::with_software_queries(&ctx, &vertices(), QUAD, None)?;
    let chain = LodChain::new(&mesh);
    // Looking into a camera-visible mirror, the first hit in its reflection
    // is another metal panel. Only the next reflection can see the red card.
    // Neither the original camera nor direct lighting can see that card.
    let mirror = pbr::Material {
        metallic: 1.,
        roughness: 0.,
        ray_visibility: pbr::RayVisibility::CameraOnly,
        ..matte()
    };
    let materials = [
        mirror,
        pbr::Material {
            metallic: 1.,
            roughness: 0.15,
            ray_visibility: pbr::RayVisibility::Secondary,
            ..matte()
        },
        pbr::Material {
            ray_visibility: pbr::RayVisibility::Secondary,
            ..colored([1., 0.25, 0.])
        },
    ];
    let instances = [(0, 0.), (1, 1.), (2, -1.)].map(|(material, z)| pbr::Instance {
        geometry: &chain,
        motion_id: 1 + material as u64,
        material,
        model: Mat4::from_translation(Vec3::Z * z) * Mat4::from_scale(Vec3::splat(12.)),
    });
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &materials,
        instances: &instances,
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    let mut renderer = Renderer::new(&ctx);
    let target = ctx.create_texture(63, 49)?;
    for view in [ViewMode::Beauty, ViewMode::Reflections] {
        let cfg = Settings {
            view,
            reflections: Some(Reflections {
                screen_steps: 0,
                ..Default::default()
            }),
            ..direct_only()
        };
        renderer
            .render(&scene, &target, View::default(), cfg, &[])?
            .wait()?;
        let pixels = dev.read_f32(renderer.linear().unwrap())?;
        let mut rgb = Vec3::ZERO;
        for p in &pixels {
            rgb += Vec3::new(p[0], p[1], p[2]);
        }
        rgb /= pixels.len() as f32;
        assert!(
            (rgb - Vec3::new(1., 0.25, 0.)).abs().max_element() < 0.04,
            "{view:?} double reflection {rgb:?}"
        );
    }
    Ok(())
}

#[test]
fn hybrid_transmission_continues_into_delta_reflection() -> Result<()> {
    use std::f32::consts::{FRAC_PI_2, FRAC_PI_4};

    let ctx = graphics::context()?;
    let device = SamplingDevice::new(&ctx);
    let (atlas, ready) = pbr::Atlas::upload(&ctx, [])?;
    ready.wait()?;
    let mut slab = vertices().to_vec();
    for v in &mut slab {
        v.position[2] = 0.75;
    }
    slab.extend(vertices().map(|mut v| {
        v.position[2] = 0.5;
        v.normal = [0., 0., -1.];
        v
    }));
    let slab_indices = [0, 1, 2, 2, 3, 0, 4, 6, 5, 6, 4, 7];
    let slab_mesh = Mesh::with_software_queries(&ctx, &slab, &slab_indices, None)?;
    let quad_mesh = Mesh::with_software_queries(&ctx, &vertices(), QUAD, None)?;
    let slab = LodChain::new(&slab_mesh);
    let quad = LodChain::new(&quad_mesh);
    let emission = [0.1, 0.8, 0.3];
    let materials = [
        pbr::Material {
            roughness: 0.,
            ior: 1.5,
            thickness: 0.25,
            transmission: 1.,
            specular: 1.,
            ..matte()
        },
        pbr::Material {
            roughness: 0.,
            metallic: 1.,
            ..matte()
        },
        pbr::Material {
            ray_visibility: pbr::RayVisibility::Secondary,
            ..colored(emission)
        },
    ];
    // The center ray crosses both slab faces, then turns sideways at
    // the tilted mirror. Neither the camera nor the front Fresnel
    // reflection can see the luminous card.
    let instances = [
        pbr::Instance {
            geometry: &slab,
            motion_id: 1,
            material: 0,
            model: Mat4::IDENTITY,
        },
        pbr::Instance {
            geometry: &quad,
            motion_id: 2,
            material: 1,
            model: Mat4::from_rotation_y(FRAC_PI_4) * Mat4::from_scale(Vec3::splat(0.1)),
        },
        pbr::Instance {
            geometry: &quad,
            motion_id: 3,
            material: 2,
            model: Mat4::from_translation(Vec3::X)
                * Mat4::from_rotation_y(-FRAC_PI_2)
                * Mat4::from_scale(Vec3::splat(0.08)),
        },
    ];
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &materials,
        instances: &instances,
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 4,
    };
    let target = ctx.create_texture(25, 25)?;
    for intersection in modes(&device) {
        let cfg = Settings {
            intersection,
            view: ViewMode::Transmission,
            reflections: Some(Reflections {
                screen_steps: 0,
                transmission_layers: 2,
                ..Default::default()
            }),
            ..direct_only()
        };
        let mut renderer = Renderer::new(&ctx);
        renderer
            .render(&scene, &target, View::default(), cfg, &[])?
            .wait()?;
        let pixel = device.read_f32(renderer.linear().unwrap())?[12 * 25 + 12];
        for (actual, value) in pixel[..3].iter().zip(emission) {
            let expected = value * 0.96_f32.powi(2);
            assert!(
                (*actual - expected).abs() < 0.002,
                "{intersection:?}: transmitted reflection {pixel:?}, expected two Fresnel crossings"
            );
        }
    }
    ctx.check_validation()?;
    Ok(())
}

/// A mirror sees a metallic panel lit by a virtual sphere. With a narrow
/// field of view every pixel approximates the same normal-incidence integral.
/// A single uniform light sample preserves the mean but produces rare spikes.
#[test]
fn hybrid_glossy_cap_preserves_flux_and_suppresses_outliers() -> Result<()> {
    let ctx = graphics::context()?;
    let dev = SamplingDevice::new(&ctx);
    let (atlas, ready) = pbr::Atlas::upload(&ctx, [])?;
    ready.wait()?;
    let mesh = Mesh::with_software_queries(&ctx, &vertices(), QUAD, None)?;
    let chain = LodChain::new(&mesh);
    let materials = [
        pbr::Material {
            metallic: 1.,
            roughness: 0.,
            ray_visibility: pbr::RayVisibility::CameraOnly,
            ..matte()
        },
        pbr::Material {
            metallic: 1.,
            roughness: 0.2,
            ray_visibility: pbr::RayVisibility::Secondary,
            ..matte()
        },
    ];
    let instances = [0, 1].map(|material| pbr::Instance {
        geometry: &chain,
        material,
        motion_id: 1 + material as u64,
        model: Mat4::from_translation(Vec3::Z * material as f32),
    });
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &materials,
        instances: &instances,
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    let view = View {
        vertical_fov: 0.005,
        ..View::default()
    };
    let mut lamp = Light::new(
        LightKind::Point {
            position: [0., 0., 0.5],
        },
        [std::f32::consts::PI / 16.; 3],
    );
    lamp.radius = 0.25;
    let mut renderer = Renderer::new(&ctx);
    let target = ctx.create_texture(129, 129)?;
    for intersection in modes(&dev) {
        let cfg = Settings {
            intersection,
            view: ViewMode::Reflections,
            reflections: Some(Reflections {
                screen_steps: 0,
                min_rate: 1.,
                ..Default::default()
            }),
            ..direct_only()
        };
        renderer
            .render(&scene, &target, view, cfg, &[lamp])?
            .wait()?;
        let pixels = dev.read_f32(renderer.linear().unwrap())?;
        let n = pixels.len() as f32;
        let mean = pixels.iter().map(|p| p[0]).sum::<f32>() / n;
        let rms = (pixels.iter().map(|p| p[0] * p[0]).sum::<f32>() / n).sqrt();
        // Unit radiance, 30 degree cap. The GGX mass for half-angles
        // through 15 degrees is ~0.978 before the small masking loss.
        assert!(
            (mean - 0.978).abs() < 0.08,
            "{intersection:?} mean {mean} rms {rms}"
        );
        assert!(rms < 2.4 * mean, "{intersection:?} mean {mean} rms {rms}");
    }
    Ok(())
}

/// A camera-only mirror sees a moving matte card behind the camera.
/// The mirror and its depth are constant during the entire sequence.
#[test]
fn hybrid_mirror_follows_a_moving_hidden_receiver() -> Result<()> {
    moving_receiver(false)
}

#[test]
fn hybrid_two_mirrors_follow_a_moving_hidden_receiver() -> Result<()> {
    moving_receiver(true)
}

fn moving_receiver(turn: bool) -> Result<()> {
    let ctx = graphics::context()?;
    let dev = SamplingDevice::new(&ctx);
    let (atlas, ready) = pbr::Atlas::upload(&ctx, [])?;
    ready.wait()?;
    let mesh = Mesh::with_software_queries(&ctx, &vertices(), QUAD, None)?;
    let chain = LodChain::new(&mesh);
    let materials = [
        pbr::Material {
            ray_visibility: pbr::RayVisibility::CameraOnly,
            roughness: 0.,
            metallic: 1.,
            ..matte()
        },
        pbr::Material {
            color: [0.1, 0.25, 0.8, 1.],
            roughness: 0.,
            ..matte()
        },
        pbr::Material {
            color: [0.8, 0.25, 0.1, 1.],
            roughness: 0.,
            ..matte()
        },
        pbr::Material {
            ray_visibility: pbr::RayVisibility::Secondary,
            roughness: 0.,
            metallic: 1.,
            ..matte()
        },
    ];
    let key = Light::new(
        LightKind::Directional {
            // A key along the fold plane cannot be blocked by the
            // secondary mirror. Keep the same incident irradiance.
            direction: if turn {
                [
                    0.,
                    -std::f32::consts::FRAC_1_SQRT_2,
                    std::f32::consts::FRAC_1_SQRT_2,
                ]
            } else {
                [0., 0., 1.]
            },
        },
        [std::f32::consts::PI * if turn { std::f32::consts::SQRT_2 } else { 1. }; 3],
    );
    let target = ctx.create_texture(144, 96)?;
    for intersection in modes(&dev) {
        let mut renderer = Renderer::new(&ctx);
        let cfg = Settings {
            intersection,
            indirect: Cascades {
                levels: 1,
                capacity: 1024,
                ..Default::default()
            },
            specular: Denoiser::Nrd,
            diffuse: Denoiser::Nrd,
            reflections: Some(Reflections {
                screen_steps: 0,
                ..Default::default()
            }),
            environment: [0.02; 3],
            ..direct_only()
        };
        let mut check = |x: f32| -> Result<f32> {
            let mut instances = [(0., 0., 1.), (0., 9., 4.), (x, 5., 0.2)]
                .into_iter()
                .enumerate()
                .map(|(material, (x, z, scale))| pbr::Instance {
                    geometry: &chain,
                    material,
                    motion_id: 1 + material as u64,
                    model: Mat4::from_translation(Vec3::new(x, 0., z))
                        * Mat4::from_scale(Vec3::splat(scale)),
                })
                .collect::<Vec<_>>();
            if turn {
                // Fold the same chart through a mirror behind the eye.
                // Its normal (0,1,1) maps the +Z camera bounce to -Y.
                let bend = 3.5 * Vec3::Z;
                let fold = Mat4::from_translation(bend)
                    * Mat4::from_rotation_x(std::f32::consts::FRAC_PI_2)
                    * Mat4::from_translation(-bend);
                for card in &mut instances[1..] {
                    card.model = fold * card.model;
                }
                instances.push(pbr::Instance {
                    geometry: &chain,
                    material: 3,
                    motion_id: 4,
                    model: Mat4::from_translation(bend)
                        * Mat4::from_rotation_x(-std::f32::consts::FRAC_PI_4)
                        * Mat4::from_scale(Vec3::splat(3.)),
                });
            }
            let scene = pbr::Scene {
                atlas: &atlas,
                materials: &materials,
                instances: &instances,
                msaa: Msaa::Off,
                max_error_pixels: 0.,
                max_transparent_layers: 1,
            };
            renderer
                .render(&scene, &target, View::default(), cfg, &[key])?
                .wait()?;
            if std::env::var("TILEINK_REQUIRE_NRD_CONTROLS").as_deref() == Ok("1") {
                assert_eq!(renderer.report().unwrap().diffuse, Denoiser::Nrd);
            }
            let image = dev.read_f32(renderer.linear().unwrap())?;
            // At 8 units virtual distance, x = ±1.6 projects to ±16.6 px.
            let contrast = |cx: usize| -> f32 {
                (45..51)
                    .map(|y| {
                        image[y * 144 + cx - 3..y * 144 + cx + 3]
                            .iter()
                            .map(|p| p[0] - p[2])
                            .sum::<f32>()
                    })
                    .sum::<f32>()
                    / 36.
            };
            Ok(contrast(89) - contrast(55))
        };
        for _ in 0..29 {
            check(-1.6)?;
        }
        let start = check(-1.6)?;
        check(-0.8)?;
        check(0.)?;
        check(0.8)?;
        let end = check(1.6)?;
        assert!(
            start < -0.55 && end > 0.55,
            "{intersection:?}: {start} -> {end}"
        );
    }
    ctx.check_validation()?;
    Ok(())
}

/// A mirror sees a Lambertian target under a uniform environment. The
/// reflected irradiance is known. Bypass the SDK's own blur to check that
/// the input signal gets less noisy without carrying energy across frames.
#[test]
fn hybrid_mirror_reuse_reduces_noise_and_forgets_previous_illumination() -> Result<()> {
    let ctx = graphics::context()?;
    let dev = SamplingDevice::new(&ctx);
    let (atlas, ready) = pbr::Atlas::upload(&ctx, [])?;
    ready.wait()?;
    let mesh = Mesh::with_software_queries(&ctx, &vertices(), QUAD, None)?;
    let chain = LodChain::new(&mesh);
    let materials = [
        pbr::Material {
            ray_visibility: pbr::RayVisibility::CameraOnly,
            roughness: 0.,
            metallic: 1.,
            ..matte()
        },
        pbr::Material {
            ray_visibility: pbr::RayVisibility::Secondary,
            ..matte()
        },
    ];
    let instances = [0, 1].map(|i| pbr::Instance {
        geometry: &chain,
        material: i,
        motion_id: 1 + i as u64,
        model: Mat4::from_translation(Vec3::Z * i as f32) * Mat4::from_scale(Vec3::splat(8.)),
    });
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &materials,
        instances: &instances,
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    let mut renderer = Renderer::new(&ctx);
    // Exercise a partial tile in both dimensions as well as the center.
    let target = ctx.create_texture(111, 75)?;
    let mut sample = |levels, channel: usize| -> Result<(Denoiser, f32, f32)> {
        let mut cfg = Settings {
            indirect: Cascades {
                levels,
                spacing: 0.125,
                capacity: 128,
                ..Default::default()
            },
            specular: Denoiser::Nrd,
            reflections: Some(Reflections {
                screen_steps: 0,
                ..Default::default()
            }),
            ..direct_only()
        };
        cfg.environment[channel] = 1.;
        cfg.filters.nrd.common.split_screen = 1.;
        renderer
            .render(&scene, &target, View::default(), cfg, &[])?
            .wait()?;
        let image = dev.read_f32(renderer.linear().unwrap())?;
        let mut sum = 0.;
        let mut sq = 0.;
        for p in &image {
            assert!(
                p[..3].iter().all(|v| v.is_finite()) && p[2 - channel].abs() < 0.003,
                "stale mirror irradiance {p:?}"
            );
            sum += p[channel];
            sq += p[channel] * p[channel];
        }
        let mean = sum / image.len() as f32;
        Ok((
            renderer.report().unwrap().specular,
            mean,
            sq / image.len() as f32 - mean * mean,
        ))
    };
    let (filter, raw, noisy) = sample(0, 0)?;
    if std::env::var("TILEINK_REQUIRE_NRD_CONTROLS").as_deref() == Ok("1") {
        assert_eq!(filter, Denoiser::Nrd);
    }
    for channel in [0, 2] {
        let (_, mean, variance) = sample(1, channel)?;
        assert!(
            (raw - 1.).abs() < 0.12 && (mean - 1.).abs() < 0.12,
            "mirror mean {raw} -> {mean}"
        );
        if filter == Denoiser::Nrd {
            assert!(
                variance < noisy * 0.5,
                "mirror variance {noisy} -> {variance}"
            );
        }
    }
    ctx.check_validation()?;
    Ok(())
}

/// Three sources use a receiver-independent proposal. A mostly uniform
/// panorama has a known integral on a white Lambertian surface. The odd
/// border uses private draws while full groups use shared draws.
#[test]
fn hybrid_panorama_draws_replay_across_tiles_and_environment_changes() -> Result<()> {
    let ctx = graphics::context()?;
    let device = SamplingDevice::new(&ctx);
    let (atlas, ready) = pbr::Atlas::upload(&ctx, [])?;
    ready.wait()?;
    let mesh = Mesh::with_software_queries(&ctx, &vertices(), QUAD, None)?;
    let chain = LodChain::new(&mesh);
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &[matte()],
        instances: &[pbr::Instance {
            geometry: &chain,
            motion_id: 1,
            material: 0,
            model: Mat4::IDENTITY,
        }],
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    let lamps = [[0., 0., -1.], [0., 0., 1.]].map(|direction| {
        Light::new(
            LightKind::Directional { direction },
            [0., std::f32::consts::FRAC_PI_4, 0.],
        )
    });
    let target = ctx.create_texture(257, 257)?;
    let mut renderer = Renderer::new(&ctx);
    let mut settings = direct_only();
    settings.direct.key = KeyLight::None;
    for channel in [0, 2] {
        let mut panorama = [[0.; 3]; 32];
        for (i, pixel) in panorama.iter_mut().enumerate() {
            pixel[channel] = if i % 2 == 0 { 0.45 } else { 0.55 };
        }
        renderer.set_environment(Some(GpuEnvironment::from_latlong(
            &device,
            [8, 4],
            &panorama,
        )?))?;
        for frame in 0..3 {
            renderer
                .render(&scene, &target, View::default(), settings, &lamps)?
                .wait()?;
            assert_eq!(renderer.report().unwrap().history_valid, frame != 0);
        }
        let pixels = device.read_f32(renderer.linear().unwrap())?;
        let mut sums = [[0.0f64; 3]; 2];
        let mut counts = [0u32; 2];
        for (i, pixel) in pixels.iter().enumerate() {
            let tail = usize::from(i % 257 == 256 || i / 257 == 256);
            counts[tail] += 1;
            for c in 0..3 {
                sums[tail][c] += f64::from(pixel[c]);
            }
        }
        for (sum, n) in sums.into_iter().zip(counts) {
            let avg = sum.map(|a| a / f64::from(n));
            assert!(
                (avg[channel] - 0.5).abs() < 0.08
                    && (avg[1] - 0.25).abs() < 0.06
                    && avg[2 - channel] < 0.0001,
                "panorama channel {channel}, {n} pixels {avg:?}"
            );
        }
    }
    ctx.check_validation()?;
    Ok(())
}

fn interface_box(ctx: &NativeContext) -> Result<Mesh> {
    let mut verts = Vec::new();
    let mut indices = Vec::new();
    for (n, u) in [(Vec3::X, Vec3::Y), (Vec3::Y, Vec3::Z), (Vec3::Z, Vec3::X)] {
        for sign in [-1., 1.] {
            let normal = n * sign;
            let v = normal.cross(u);
            let i = verts.len() as u32;
            for q in [-u - v, u - v, u + v, -u + v] {
                verts.push(Vertex {
                    position: (normal + q).to_array(),
                    normal: normal.to_array(),
                    uv: [0.; 2],
                });
            }
            indices.extend(QUAD.iter().map(|k| i + k));
        }
    }
    Ok(Mesh::with_software_queries(ctx, &verts, &indices, None)?)
}

/// Both camera-side lobes survive the first refracting segment. Returning
/// from the back interface costs one reflection and another front crossing,
/// but it never enters a second layer. Compare linear energy before NRD.
#[test]
fn hybrid_partial_return_keeps_the_emitter_behind_the_camera() -> Result<()> {
    let ctx = graphics::context()?;
    let dev = SamplingDevice::new(&ctx);
    let (atlas, ready) = pbr::Atlas::upload(&ctx, [])?;
    ready.wait()?;
    let glass = interface_box(&ctx)?;
    let plate = Mesh::with_software_queries(&ctx, &vertices(), QUAD, None)?;
    let box_lod = LodChain::new(&glass);
    let quad = LodChain::new(&plate);
    let instance = |material, model| pbr::Instance {
        material,
        geometry: if material == 0 { &box_lod } else { &quad },
        motion_id: material as u64 + 1,
        model,
    };
    let emit = |rgb| pbr::Material {
        color: [0., 0., 0., 1.],
        emissive: rgb,
        emissive_strength: 1.,
        ..matte()
    };
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &[
            pbr::Material {
                specular: 1.,
                roughness: 0.,
                transmission: 1.,
                thickness: 2.,
                ior: 1.5,
                ..matte()
            },
            emit([1., 0., 0.]),
            emit([0., 1., 0.]),
        ],
        instances: &[
            instance(0, Mat4::IDENTITY),
            instance(
                1,
                Mat4::from_translation(Vec3::Z * 4.) * Mat4::from_rotation_y(std::f32::consts::PI),
            ),
            instance(2, Mat4::from_translation(-Vec3::Z * 2.)),
        ],
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 4,
    };
    let target = ctx.create_texture(9, 9)?;
    for intersection in modes(&dev) {
        let mut renderer = Renderer::new(&ctx);
        for depth in [2, 3] {
            let settings = Settings {
                intersection,
                view: ViewMode::Transmission,
                reflections: Some(Reflections {
                    screen_steps: 0,
                    transmission_layers: 1,
                    max_optical_bounces: std::num::NonZeroU32::new(depth),
                    ..Default::default()
                }),
                environment: [0.; 3],
                ..direct_only()
            };
            let view = View {
                vertical_fov: 0.02,
                ..View::default()
            };
            renderer
                .render(&scene, &target, view, settings, &[])?
                .wait()?;
            let rgb = Vec3::from_slice(&dev.read_f32(renderer.linear().unwrap())?[40]);
            // T T reaches green. T R T reaches red at the next depth.
            let expected = Vec3::new(if depth == 3 { 0.04 } else { 0. }, 1., 0.) * 0.96 * 0.96;
            assert!(
                (rgb - expected).abs().max_element() < 0.002,
                "{intersection:?} depth {depth} {rgb} vs {expected}"
            );
        }
    }
    // A matte receiver activates the rear probe. It owns the transmitted
    // diffuse signal, but not the partial return toward the red source.
    let mut materials = scene.materials.to_vec();
    materials[2] = pbr::Material {
        color: [0., 1., 0., 1.],
        specular: 0.,
        ..matte()
    };
    let matte_scene = pbr::Scene {
        materials: &materials,
        ..scene
    };
    let target = ctx.create_texture(96, 64)?;
    for intersection in modes(&dev) {
        let mut renderer = Renderer::new(&ctx);
        let settings = Settings {
            intersection,
            diffuse: Denoiser::Nrd,
            specular: Denoiser::Nrd,
            indirect: Cascades {
                levels: 1,
                ..Default::default()
            },
            reflections: Some(Reflections {
                screen_steps: 0,
                transmission_layers: 1,
                max_optical_bounces: std::num::NonZeroU32::new(3),
                ..Default::default()
            }),
            environment: [0.; 3],
            ..direct_only()
        };
        let view = View {
            vertical_fov: 0.02,
            ..View::default()
        };
        for _ in 0..4 {
            renderer
                .render(&matte_scene, &target, view, settings, &[])?
                .wait()?;
        }
        let pixels = dev.read_f32(renderer.linear().unwrap())?;
        let red = pixels.iter().map(|p| p[0]).sum::<f32>() / pixels.len() as f32;
        let expected = 0.04 + 0.96 * 0.04 * 0.96;
        assert!(
            (red - expected).abs() < 0.004,
            "{intersection:?} {red} vs {expected}"
        );
    }
    // Narrow the emitter so its two reflected images have distinct edges.
    // The green receiver contributes no red, even after REBLUR.
    let narrow = [
        instance(0, Mat4::IDENTITY),
        instance(
            1,
            Mat4::from_translation(Vec3::new(0.045, 0., 4.))
                * Mat4::from_rotation_y(std::f32::consts::PI)
                * Mat4::from_scale(Vec3::new(0.0055, 1., 1.)),
        ),
        instance(2, Mat4::from_translation(-Vec3::Z * 2.)),
    ];
    let narrow_scene = pbr::Scene {
        instances: &narrow,
        ..matte_scene
    };
    for intersection in modes(&dev) {
        let mut renderer = Renderer::new(&ctx);
        let mut settings = Settings {
            intersection,
            indirect: Cascades {
                levels: 1,
                ..Default::default()
            },
            reflections: Some(Reflections {
                screen_steps: 0,
                transmission_layers: 1,
                max_optical_bounces: std::num::NonZeroU32::new(3),
                ..Default::default()
            }),
            environment: [0.; 3],
            ..direct_only()
        };
        let view = View {
            vertical_fov: 0.02,
            ..View::default()
        };
        renderer
            .render(&narrow_scene, &target, view, settings, &[])?
            .wait()?;
        let baseline = dev.read_f32(renderer.linear().unwrap())?;
        assert!(
            baseline
                .iter()
                .any(|p| (p[0] - 0.96 * 0.04 * 0.96).abs() < 0.002)
        );
        assert!(baseline.iter().any(|p| p[0] < 0.002));
        settings.specular = Denoiser::Nrd;
        for _ in 0..4 {
            renderer
                .render(&narrow_scene, &target, view, settings, &[])?
                .wait()?;
        }
        if std::env::var_os("TILEINK_NRD").is_some() {
            assert_eq!(renderer.report().unwrap().specular, Denoiser::Nrd);
        }
        let filtered = dev.read_f32(renderer.linear().unwrap())?;
        let error = baseline
            .iter()
            .zip(&filtered)
            .map(|(a, b)| (a[0] - b[0]).abs())
            .fold(0., f32::max);
        assert!(
            error < 0.004,
            "{intersection:?} red lamp edge error {error}"
        );
    }
    ctx.check_validation()?;
    Ok(())
}

/// Enter on +Z, turn at +X and +Y under total internal reflection,
/// leave on -Z. Only this path reaches the small emitter at (-.3,-.08).
#[test]
fn hybrid_internal_turns_do_not_spend_transmission_layers() -> Result<()> {
    check_internal_turns(0., false)
}

/// All bands see the same two total reflections. At the emitter plane
/// IOR 1.3, 1.5 and 1.7 land at x ≈ -0.386, -0.301 and -0.233.
/// Only green falls inside the white emitter's x range [-0.33, -0.27].
#[test]
fn hybrid_glass_dispersion_preserves_band_through_internal_turns() -> Result<()> {
    check_internal_turns(0.2, false)
}

#[test]
fn path_dispersion_keeps_wavelength_across_the_slab() -> Result<()> {
    check_internal_turns(0., true)?;
    check_internal_turns(0.2, true)
}

fn check_internal_turns(dispersion: f32, path: bool) -> Result<()> {
    let ctx = graphics::context()?;
    let dev = SamplingDevice::new(&ctx);
    let (atlas, ready) = pbr::Atlas::upload(&ctx, [])?;
    ready.wait()?;
    let glass = interface_box(&ctx)?;
    let mesh = Mesh::with_software_queries(&ctx, &vertices(), QUAD, None)?;
    let block = LodChain::new(&glass);
    let quad = LodChain::new(&mesh);
    let materials = [
        pbr::Material {
            specular: 1.,
            roughness: 0.,
            transmission: 1.,
            thickness: 2.,
            ior: 1.5,
            dispersion,
            ..matte()
        },
        pbr::Material {
            color: [0., 0., 0., 1.],
            emissive: [1.; 3],
            emissive_strength: 1.,
            ..matte()
        },
    ];
    // vertices() spans -4..4. Leave the original depth test unchanged.
    let extent = if dispersion > 0. { 0.0075 } else { 0.03 };
    let instances = [
        pbr::Instance {
            material: 0,
            motion_id: 1,
            geometry: &block,
            model: Mat4::from_scale(Vec3::new(0.30, 0.365, 1.)),
        },
        pbr::Instance {
            material: 1,
            motion_id: 2,
            geometry: &quad,
            model: Mat4::from_translation(Vec3::new(-0.30, -0.08, -2.))
                * Mat4::from_scale(Vec3::new(extent, extent, 1.)),
        },
    ];
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &materials,
        instances: &instances,
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 4,
    };
    let target = ctx.create_texture(16, 16)?;
    let view = View {
        camera: glam::camera::rh::view::look_to_mat4(
            Vec3::new(-0.8, -0.72, 3.),
            Vec3::new(0.4, 0.36, -1.).normalize(),
            Vec3::Y,
        ),
        vertical_fov: 0.008,
        ..View::default()
    };
    if path {
        use tileink::scene3d::Renderer3D;
        let mut renderer = Renderer3D::new(&ctx);
        let output = pbr::RayView::Transmission;
        renderer.set_ray_view(output);
        let settings = pbr::RaySettings {
            environment: [0.; 3],
            single_frame: true,
            samples: 16,
            path_roulette: false,
            bounces: 6,
            ..Default::default()
        };
        scene
            .render_rays(&mut renderer, &target, [16, 16], view, settings, &[])?
            .wait()?;
        let check = |which: &str, p: [f32; 4]| {
            if dispersion == 0. {
                assert!(p[1] > 0.5 && p[0] == p[1] && p[2] == p[1], "{which} {p:?}");
            } else {
                assert!(p[0] < 0.01 && p[1] > 0.5 && p[2] < 0.01, "{which} {p:?}");
            }
        };
        check(
            "beauty",
            dev.read_f32(renderer.ray_output().unwrap())?[8 * 16 + 8],
        );
        check(
            "transmission",
            renderer.capture_ray_view(output)?.1[8 * 16 + 8],
        );
        let mut reference = renderer.begin_ray_reference(view, [8, 8], [1, 1])?;
        reference.advance_batch(&renderer, 8)?;
        reference.advance_batch(&renderer, 8)?;
        check("reference", reference.read_linear()?[0]);
        return Ok(());
    }
    for intersection in modes(&dev) {
        // Four interactions are needed despite entering just one layer.
        let depths = if dispersion > 0. {
            &[(1, Some(4))][..]
        } else {
            &[(0, None), (1, None), (4, None), (4, Some(3)), (1, Some(4))][..]
        };
        for &(layers, limit) in depths {
            let cfg = Settings {
                intersection,
                view: ViewMode::Transmission,
                reflections: Some(Reflections {
                    screen_steps: 0,
                    transmission_layers: layers,
                    max_optical_bounces: limit.and_then(std::num::NonZeroU32::new),
                    ..Default::default()
                }),
                ..direct_only()
            };
            let mut renderer = Renderer::new(&ctx);
            renderer.render(&scene, &target, view, cfg, &[])?.wait()?;
            let values = dev.read_f32(renderer.linear().unwrap())?;
            let mean =
                values.iter().map(|p| Vec3::from_slice(p)).sum::<Vec3>() / values.len() as f32;
            // Two air/glass transmissions and two lossless internal turns.
            let expected = if layers == 0 || limit == Some(3) {
                Vec3::ZERO
            } else if dispersion > 0. {
                Vec3::Y * 0.92
            } else {
                Vec3::splat(0.92)
            };
            assert!(
                (mean - expected).abs().max_element() < 0.01,
                "{intersection:?} layers={layers}, transmission={mean}"
            );
        }
    }
    if dispersion == 0. {
        // D104. The same two internal turns now end at a matte card.
        // A small offset area light produces a spatially smooth signal.
        let materials = [materials[0].clone(), matte(), materials[1].clone()];
        let [block_instance, card_instance] = instances;
        let instances = [
            block_instance,
            card_instance,
            pbr::Instance {
                material: 2,
                motion_id: 3,
                geometry: &quad,
                model: Mat4::from_translation(Vec3::new(0.42, -0.08, -1.45))
                    * Mat4::from_scale(Vec3::new(0.075, 0.075, 1.)),
            },
        ];
        let scene = pbr::Scene {
            materials: &materials,
            instances: &instances,
            atlas: &atlas,
            msaa: Msaa::Off,
            max_error_pixels: 0.,
            max_transparent_layers: 4,
        };
        let target = ctx.create_texture(96, 64)?;
        for intersection in modes(&dev) {
            let mut renderer = Renderer::new(&ctx);
            let settings = Settings {
                intersection,
                diffuse: Denoiser::Nrd,
                specular: Denoiser::Nrd,
                indirect: Cascades {
                    levels: 1,
                    ..Default::default()
                },
                reflections: Some(Reflections {
                    screen_steps: 0,
                    transmission_layers: 1,
                    max_optical_bounces: std::num::NonZeroU32::new(4),
                    ..Default::default()
                }),
                environment: [0.; 3],
                ..direct_only()
            };
            for _ in 0..6 {
                renderer
                    .render(&scene, &target, view, settings, &[])?
                    .wait()?;
            }
            let pixels = dev.read_f32(renderer.linear().unwrap())?;
            let mut signal = 0.;
            let mut difference = 0.;
            for row in pixels.as_chunks::<96>().0.iter().skip(8).take(48) {
                for pair in row[12..84].windows(2) {
                    signal += pair[0][0];
                    difference += (pair[0][0] - pair[1][0]).abs();
                }
            }
            let mean = signal / (48. * 71.);
            assert!((0.04..0.07).contains(&mean), "{intersection:?} mean {mean}");
            if renderer.report().unwrap().diffuse == Denoiser::Nrd {
                // The card spans only a few centimetres. On this arc,
                // adjacent samples should resolve the same smooth field.
                assert!(
                    difference < 0.01 * signal,
                    "{intersection:?} neighbor difference {}",
                    difference / signal
                );
            }
        }
    }
    ctx.check_validation()?;
    Ok(())
}

/// A receiver directly under the top face of a glass block can only
/// see the external luminous ceiling by refraction. The cone of directions
/// escaping to air subtends 1 / eta^2 of its cosine-weighted hemisphere.
#[test]
fn hybrid_diffuse_inside_glass_can_reach_an_exterior_light() -> Result<()> {
    check_diffuse_in_glass(GlassProbe::Outside)
}

#[test]
fn hybrid_matte_receiver_beyond_glass_can_see_an_exterior_light() -> Result<()> {
    check_diffuse_in_glass(GlassProbe::Behind)
}

#[test]
fn hybrid_camera_inside_glass_accounts_for_the_first_segment() -> Result<()> {
    check_diffuse_in_glass(GlassProbe::Inside)
}

#[test]
fn hybrid_dispersion_reaches_a_diffuse_receiver() -> Result<()> {
    check_diffuse_in_glass(GlassProbe::Slab)?;
    check_diffuse_in_glass(GlassProbe::PhysicalSlab)
}

#[derive(Clone, Copy)]
enum GlassProbe {
    Outside,
    Behind,
    Inside,
    Slab,
    PhysicalSlab,
}

fn check_diffuse_in_glass(probe: GlassProbe) -> Result<()> {
    let inside = matches!(probe, GlassProbe::Inside);
    let behind = matches!(probe, GlassProbe::Behind);
    let slab = matches!(probe, GlassProbe::Slab | GlassProbe::PhysicalSlab);
    let shift = if slab { 2. } else { 0. };
    let ctx = graphics::context()?;
    let dev = SamplingDevice::new(&ctx);
    let (atlas, ready) = pbr::Atlas::upload(&ctx, [])?;
    ready.wait()?;
    let glass = interface_box(&ctx)?;
    let mesh = Mesh::with_software_queries(&ctx, &vertices(), QUAD, None)?;
    let block = LodChain::new(&glass);
    let quad = LodChain::new(&mesh);
    let materials = [
        pbr::Material {
            specular: 1.,
            roughness: 0.,
            transmission: 1.,
            thickness: 2.,
            attenuation_color: [0.5, 1., 1.],
            attenuation_distance: if inside { 1. } else { f32::INFINITY },
            dispersion: if matches!(probe, GlassProbe::Slab) {
                0.4
            } else {
                0.
            },
            abbe_number: matches!(probe, GlassProbe::PhysicalSlab).then_some(4.),
            ior: 1.5,
            ..matte()
        },
        pbr::Material {
            roughness: 1.,
            ..matte()
        },
        pbr::Material {
            color: [0., 0., 0., 1.],
            emissive: [1.; 3],
            emissive_strength: 1.,
            ray_visibility: pbr::RayVisibility::Secondary,
            ..matte()
        },
    ];
    let large = Mat4::from_scale(Vec3::new(100., 100., 1.));
    let instances = [
        pbr::Instance {
            material: 0,
            motion_id: 1,
            geometry: &block,
            model: Mat4::from_translation(Vec3::Z * shift) * large,
        },
        pbr::Instance {
            material: 1,
            motion_id: 2,
            geometry: &quad,
            model: Mat4::from_translation(if behind { -1.5 * Vec3::Z } else { Vec3::ZERO }) * large,
        },
        pbr::Instance {
            material: 2,
            motion_id: 3,
            geometry: &quad,
            model: Mat4::from_translation(Vec3::Z * (2. + shift)) * large,
        },
    ];
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &materials,
        instances: &instances,
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 4,
    };
    let target = ctx.create_texture(128, 128)?;
    for intersection in modes(&dev) {
        let cfg = Settings {
            intersection,
            view: if inside || slab {
                ViewMode::Indirect
            } else {
                ViewMode::Transmission
            },
            reflections: Some(Reflections {
                screen_steps: 0,
                transmission_layers: 2,
                ..Default::default()
            }),
            indirect: Cascades {
                levels: 1,
                ..Default::default()
            },
            ..direct_only()
        };
        let mut renderer = Renderer::new(&ctx);
        renderer
            .render(
                &scene,
                &target,
                View {
                    camera: if inside || slab {
                        Mat4::from_translation(-0.5 * Vec3::Z)
                    } else {
                        View::default().camera
                    },
                    vertical_fov: 0.03,
                    ..View::default()
                },
                cfg,
                &[],
            )?
            .wait()?;
        let values = dev.read_f32(renderer.linear().unwrap())?;
        let mean = values.iter().map(|p| p[usize::from(inside)]).sum::<f32>() / values.len() as f32;
        if slab {
            // The eye and matte card are in air. All hemispherical
            // illumination must cross a parallel slab before reaching it.
            // Fresnel losses in air increase with index in both the
            // RGB and Abbe descriptions of normal dispersion.
            let green = values.iter().map(|p| p[1]).sum::<f32>() / values.len() as f32;
            let blue = values.iter().map(|p| p[2]).sum::<f32>() / values.len() as f32;
            assert!(
                mean > green && green > blue && blue > 0. && mean <= 1.001,
                "{intersection:?} {mean} {green} {blue}"
            );
            continue;
        }
        if behind {
            // The ray enters and leaves the slab before reaching the card.
            // A finite Fresnel return of about .037 cannot by itself pass.
            // The card sees the remote ceiling through two interfaces.
            assert!(
                (0.65..=1.001).contains(&mean),
                "{intersection:?}: behind slab {mean}"
            );
            continue;
        }
        if inside {
            // All light traverses at least one unit of the absorbing
            // medium on the way to the diffuse surface, including when
            // the eye sees the surface without hitting an interface.
            let red = values.iter().map(|p| p[0]).sum::<f32>() / values.len() as f32;
            assert!(
                red > 0. && red <= 0.501 * mean,
                "{intersection:?}: {red} vs {mean}"
            );
        }
        // The first escape contributes about 0.388, after Fresnel losses.
        // Additional internal reflections may increase it but cannot
        // exceed the incident unit radiance.
        assert!(
            (0.35..=1.001).contains(&mean),
            "{intersection:?}: interior {mean}"
        );
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn hybrid_secondary_glass_stays_in_the_reflected_layer() -> Result<()> {
    let ctx = graphics::context()?;
    let device = SamplingDevice::new(&ctx);
    let (atlas, ready) = pbr::Atlas::upload(&ctx, [])?;
    ready.wait()?;
    let mesh = Mesh::with_software_queries(&ctx, &vertices(), QUAD, None)?;
    let chain = LodChain::new(&mesh);
    let materials = [
        pbr::Material {
            metallic: 1.,
            roughness: 0.,
            ..matte()
        },
        pbr::Material {
            transmission: 1.,
            specular: 1.,
            ior: 1.5,
            roughness: 0.,
            ray_visibility: pbr::RayVisibility::Secondary,
            ..matte()
        },
        pbr::Material {
            ray_visibility: pbr::RayVisibility::Secondary,
            ..colored([1., 0., 0.])
        },
    ];
    let instances = [(0, 0.), (1, 0.8), (2, 1.5)].map(|(material, z)| pbr::Instance {
        geometry: &chain,
        motion_id: 1 + material as u64,
        material,
        model: Mat4::from_translation(Vec3::Z * z),
    });
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &materials,
        instances: &instances,
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 4,
    };
    for mode in modes(&device) {
        let mut renderer = Renderer::new(&ctx);
        // Fill the whole continuation list, including a partial last wave.
        for (w, h) in [(33, 25), (32, 24)] {
            let target = ctx.create_texture(w, h)?;
            for (view, layers, expected) in [
                (ViewMode::Reflections, 1, 12. / 13.),
                (ViewMode::Transmission, 1, 0.),
                (ViewMode::Reflections, 0, 0.),
            ] {
                let options = Settings {
                    intersection: mode,
                    view,
                    reflections: Some(Reflections {
                        screen_steps: 0,
                        transmission_layers: layers,
                        ..Default::default()
                    }),
                    ..direct_only()
                };
                renderer
                    .render(&scene, &target, View::default(), options, &[])?
                    .wait()?;
                let pixels = device.read_f32(renderer.linear().unwrap())?;
                let center = pixels[(w / 2 + (h / 2) * w) as usize];
                assert!(
                    (center[0] - expected).abs() < 0.001 && center[1] + center[2] < 0.001,
                    "{mode:?} {w} {view:?} layers={layers} {center:?}"
                );
                assert!(pixels.iter().flatten().all(|v| v.is_finite()));
                if expected > 0. {
                    assert!(pixels.iter().all(|p| p[0] > 0.8));
                }
            }
        }
    }
    // A weak secondary interface can still reveal an intense source.
    // Its mean signal must survive both the split queue and reconstruction.
    let mut dark = materials;
    dark[1].color = [0.025, 0.025, 0.025, 1.];
    dark[2].emissive_strength = 40.;
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &dark,
        instances: &instances,
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 4,
    };
    let target = ctx.create_texture(128, 96)?;
    let mut renderer = Renderer::new(&ctx);
    for min_rate in [0.25, 1.] {
        let options = Settings {
            specular: Denoiser::Nrd,
            reflections: Some(Reflections {
                screen_steps: 0,
                min_rate,
                transmission_layers: 1,
                ..Default::default()
            }),
            ..direct_only()
        };
        let mut average = 0.;
        for frame in 0..16 {
            renderer
                .render(&scene, &target, View::default(), options, &[])?
                .wait()?;
            if frame >= 8 {
                let pixels = device.read_f32(renderer.linear().unwrap())?;
                for row in &pixels.as_chunks::<128>().0[32..64] {
                    for c in &row[40..88] {
                        average += c[0] / (8. * 32. * 48.);
                    }
                }
            }
        }
        assert!(
            (average - 12. / 13.).abs() < 0.05,
            "dark pane at {min_rate}: {average}"
        );
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn hybrid_screen_hit_and_world_fallback_follow_the_same_direction() -> Result<()> {
    let ctx = graphics::context()?;
    let device = SamplingDevice::new(&ctx);
    let (atlas, ready) = pbr::Atlas::upload(&ctx, [])?;
    ready.wait()?;
    let mesh = Mesh::with_software_queries(&ctx, &vertices(), QUAD, None)?;
    let chain = LodChain::new(&mesh);
    let size = [99, 63];
    let target = ctx.create_texture(size[0], size[1])?;
    let mid = (size[1] / 2 * size[0] + size[0] / 2) as usize;
    let palette = [
        pbr::Material {
            metallic: 1.,
            roughness: 0.,
            ..matte()
        },
        colored([0.25, 0.45, 0.85]),
    ];
    let items = [
        pbr::Instance {
            geometry: &chain,
            motion_id: 1,
            material: 0,
            model: Mat4::from_rotation_y(std::f32::consts::FRAC_PI_8),
        },
        pbr::Instance {
            geometry: &chain,
            motion_id: 2,
            material: 1,
            model: Mat4::from_translation(Vec3::new(0.8, 0., 0.8))
                * Mat4::from_rotation_y(-std::f32::consts::FRAC_PI_2)
                * Mat4::from_scale(Vec3::new(0.1, 0.13, 1.)),
        },
    ];
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &palette,
        instances: &items,
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    for mode in modes(&device) {
        let mut renderer = Renderer::new(&ctx);
        for steps in [48, 0] {
            let mut settings = Settings {
                intersection: mode,
                reflections: Some(Reflections {
                    screen_steps: steps,
                    ..Default::default()
                }),
                ..direct_only()
            };
            renderer
                .render(&scene, &target, View::default(), settings, &[])?
                .wait()?;
            let rgb = device.read_f32(renderer.linear().unwrap())?[mid];
            assert!(
                (rgb[0] - 0.25).abs() < 0.001 && (rgb[2] - 0.85).abs() < 0.001,
                "{mode:?} steps {steps}: {rgb:?}"
            );
            capture(&target, size, &format!("reflection-{steps}-{mode:?}"))?;
            settings.view = ViewMode::ReflectionSource;
            renderer
                .render(&scene, &target, View::default(), settings, &[])?
                .wait()?;
            let channel = device.read_f32(renderer.linear().unwrap())?[mid];
            capture(&target, size, &format!("source-{steps}-{mode:?}"))?;
            assert_eq!(
                channel,
                if steps == 0 {
                    [1., 0., 0., 1.]
                } else {
                    [0., 1., 0., 1.]
                },
                "{mode:?} steps {steps}"
            );
        }
    }
    ctx.check_validation()?;
    Ok(())
}

/// A single varying lobe invalidates the constant dielectric table. Change
/// the map on the same renderer and verify both the data and history key.
#[test]
fn hybrid_surface_layout_follows_the_evaluated_palette() -> Result<()> {
    use tileink::scene3d::AddressMode;
    let ctx = graphics::context()?;
    let d = SamplingDevice::new(&ctx);
    let page = ctx.create_texture(2, 1)?;
    page.upload_rgba8(vec![255, 85, 255, 255, 255, 85, 255, 255])?
        .wait()?;
    let atlas = pbr::Atlas::from_gpu_layers(&page, 1)?;
    let mesh = Mesh::with_software_queries(&ctx, &vertices(), QUAD, None)?;
    let chain = LodChain::new(&mesh);
    let items = [pbr::Instance {
        geometry: &chain,
        motion_id: 9,
        material: 0,
        model: Mat4::IDENTITY,
    }];
    let size = [67, 53];
    let target = ctx.create_texture(size[0], size[1])?;
    let mut material = matte();
    let map = pbr::Map {
        image: 0,
        uv: 0,
        address: [AddressMode::Clamp; 2],
        nearest: true,
        minification: pbr::Minification::Nearest,
        offset: [0.; 2],
        scale: [1.; 2],
        rotation: 0.,
    };
    material.maps[0] = Some(map);
    material.maps[pbr::Slot::Emissive as usize] = Some(map);
    material.roughness = 0.75;
    for intersection in modes(&d) {
        let mut renderer = Renderer::new(&ctx);
        let mut constant_bytes = None;
        for (varying, history) in [
            (false, false),
            (false, true),
            (true, false),
            (true, true),
            (false, false),
        ] {
            material.maps[pbr::Slot::Surface as usize] = varying.then_some(map);
            let scene = pbr::Scene {
                atlas: &atlas,
                materials: std::slice::from_ref(&material),
                instances: &items,
                msaa: Msaa::Off,
                max_error_pixels: 0.,
                max_transparent_layers: 1,
            };
            let frame = renderer.render(
                &scene,
                &target,
                View::default(),
                Settings {
                    intersection,
                    view: ViewMode::Roughness,
                    ..direct_only()
                },
                &[],
            )?;
            let bytes = frame.stats.surface_bytes;
            frame.wait()?;
            let report = renderer.report().unwrap();
            assert_eq!(report.history_valid, history, "{report:?}");
            let px = d.read_f32(renderer.linear().unwrap())?;
            let got = px[26 * 67 + 33][0];
            let expected = if varying { 0.25 } else { 0.75 };
            assert!(
                (got - expected).abs() < 1e-5,
                "{intersection:?} {varying}: {got}"
            );
            // Constant and Tagged share a compact extent. Changing the palette
            // must invalidate history without growing the surface allocation.
            assert!(bytes > 0, "{intersection:?} missing surface accounting");
            let baseline = *constant_bytes.get_or_insert(bytes);
            assert_eq!(bytes, baseline, "{intersection:?} varying={varying}");
        }
    }
    ctx.check_validation()?;
    Ok(())
}

/// Every flat 2x2 quad has one eligible lane at minimum density. A joint
/// cosine sample always escapes. A VNDF sample can face below the horizon
/// and terminate without tracing. Neither may leave behind a stale label.
#[test]
fn hybrid_sparse_sources_do_not_inherit_a_previous_ray() -> Result<()> {
    let ctx = graphics::context()?;
    let d = SamplingDevice::new(&ctx);
    let (atlas, ready) = pbr::Atlas::upload(&ctx, [])?;
    ready.wait()?;
    let mesh = Mesh::with_software_queries(&ctx, &vertices(), QUAD, None)?;
    let chain = LodChain::new(&mesh);
    let items = [pbr::Instance {
        geometry: &chain,
        motion_id: 3,
        material: 0,
        model: Mat4::IDENTITY,
    }];
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &[pbr::Material {
            specular: 1.,
            ..matte()
        }],
        instances: &items,
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    let target = ctx.create_texture(65, 47)?;
    for intersection in modes(&d) {
        for levels in [0, 2] {
            let mut renderer = Renderer::new(&ctx);
            let options = Settings {
                intersection,
                view: ViewMode::ReflectionSource,
                reflections: Some(Reflections {
                    screen_steps: 0,
                    min_rate: 0.25,
                    ..Default::default()
                }),
                specular: Denoiser::Spatial,
                indirect: Cascades {
                    levels,
                    capacity: 128,
                    ..Default::default()
                },
                ..direct_only()
            };
            for _ in 0..4 {
                renderer
                    .render(&scene, &target, View::default(), options, &[])?
                    .wait()?;
                let px = d.read_f32(renderer.linear().unwrap())?;
                let mut sky = 0;
                for y in (14..34).step_by(2) {
                    for x in (22..42).step_by(2) {
                        let mut misses = 0;
                        for i in [0, 1, 65, 66] {
                            let value = px[y * 65 + x + i];
                            if value == [0., 0., 1., 1.] {
                                misses += 1;
                            } else {
                                assert_eq!(value, [0., 0., 0., 1.]);
                            }
                        }
                        assert!(
                            misses == 1 || (levels == 0 && misses == 0),
                            "{intersection:?} {levels} at {x},{y}: {misses}"
                        );
                        sky += misses;
                    }
                }
                assert!(
                    sky > 0,
                    "expected some traced sky rays for {intersection:?} {levels}"
                );
            }
        }
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn hybrid_live_rgba_omm_preserves_unknown_texels_and_invalidates_on_reload() -> Result<()> {
    use tileink::scene3d::AddressMode;
    let ctx = graphics::context()?;
    let device = SamplingDevice::new(&ctx);
    let image = ctx.create_texture(4, 1)?;
    let mut atlas = pbr::Atlas::from_gpu_layers(&image, 1)?;
    assert!(atlas.set_cutout_coverage(1, 1, &[0]).is_err());
    assert!(atlas.set_cutout_coverage(0, 1, &[]).is_err());
    assert!(atlas.set_cutout_coverage(0, 2, &[0, 0]).is_err());
    let floor = Mesh::with_software_queries(&ctx, &vertices(), QUAD, None)?;
    let mut mask = super::cutouts::repeated_mask();
    mask.cutoff = Some(0.5);
    let map = mask.maps[0].as_mut().unwrap();
    map.nearest = true;
    map.minification = pbr::Minification::Nearest;
    map.address = [AddressMode::Clamp; 2];
    let (mut verts, indices) = super::cutouts::tiled_vertices();
    for (i, v) in verts.iter_mut().enumerate() {
        v.uv = [if matches!(i % 4, 0 | 3) { -0.5 } else { 1.5 }, 0.5];
    }
    // Tinted, but unit vertex alpha, as in many producer-owned atlases.
    let attributes = vec![
        pbr::Attributes {
            color: [0.65, 0.5, 0.2, 1.],
            ..Default::default()
        };
        verts.len()
    ];
    let leaves = Mesh::with_software_queries(&ctx, &verts, &indices, Some(&attributes))?;
    let a = LodChain::new(&floor);
    let b = LodChain::new(&leaves);
    let items = [
        pbr::Instance {
            geometry: &a,
            motion_id: 1,
            material: 0,
            model: Mat4::IDENTITY,
        },
        pbr::Instance {
            geometry: &b,
            motion_id: 2,
            material: 1,
            model: Mat4::from_translation(Vec3::Z),
        },
    ];
    let size = [88, 48];
    let target = ctx.create_texture(size[0], size[1])?;
    let settings = direct_only();
    // Preserve each renderer across writes, including unchanged material
    // and instance masks. Re-creating the BLAS could hide a stale proof.
    let mut renderers = [[Intersection::Auto, Intersection::Software]; 2]
        .map(|modes| modes.map(|mode| (mode, Renderer::new(&ctx))));
    // Outer texels are static. The middle pair changes in place without
    // reloading the atlas. Then invert all static data on the same image.
    for (hints, alpha, expected) in [
        (Some(0), [0, 255, 0, 255], false),
        (Some(0b1000_0001), [0, 255, 0, 255], true),
        (None, [0, 0, 255, 255], true),
        (Some(0b0100_0010), [255, 0, 255, 0], true),
        (Some(0), [0, 255, 0, 255], false),
    ] {
        image
            .upload_rgba8(alpha.into_iter().flat_map(|a| [255, 255, 255, a]).collect())?
            .wait()?;
        let mapped = expected && device.supports_opacity_micromaps();
        if let Some(bits) = hints {
            assert_eq!(atlas.set_cutout_coverage(0, 1, &[bits])?, mapped);
        }
        for (view, pair) in [ViewMode::KeyVisibility, ViewMode::LinearDepth]
            .into_iter()
            .zip(&mut renderers)
        {
            let mut leaf = mask.clone();
            if view == ViewMode::KeyVisibility {
                leaf.ray_visibility = pbr::RayVisibility::Secondary;
            }
            let scene = pbr::Scene {
                atlas: &atlas,
                materials: &[matte(), leaf],
                instances: &items,
                msaa: Msaa::Off,
                max_error_pixels: 0.,
                max_transparent_layers: 1,
            };
            for &mut (intersection, ref mut renderer) in pair {
                renderer
                    .render(
                        &scene,
                        &target,
                        View::default(),
                        Settings {
                            view,
                            intersection,
                            ..settings
                        },
                        &[sun()],
                    )?
                    .wait()?;
                let report = renderer.report().unwrap();
                assert_eq!(
                    report.opacity_mapped_triangles,
                    if mapped && intersection == Intersection::Auto {
                        32
                    } else {
                        0
                    },
                    "{report:?}"
                );
                let pixels = device.read_f32(renderer.linear().unwrap())?;
                let samples = if view == ViewMode::KeyVisibility {
                    [23, 37, 50, 64]
                } else {
                    [13, 33, 54, 74]
                };
                for (x, a) in samples.into_iter().zip(alpha) {
                    let expected = if view == ViewMode::KeyVisibility {
                        if a == 0 { 1. } else { 0. }
                    } else if a == 0 {
                        0.03
                    } else {
                        0.02
                    };
                    assert!(
                        (pixels[24 * 88 + x][0] - expected).abs() < 0.001,
                        "{report:?} {view:?} x={x} {alpha:?} got {:?}",
                        pixels[24 * 88 + x]
                    );
                }
                if view == ViewMode::KeyVisibility && mapped && hints.is_none() {
                    capture(&target, size, &format!("live-cutout-{intersection:?}"))?;
                }
            }
        }
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn hybrid_spatial_filter_does_not_borrow_from_a_sharp_optical_record() -> Result<()> {
    let ctx = graphics::context()?;
    let device = SamplingDevice::new(&ctx);
    // One instance, one material, but two different signal domains.
    // The left texel is mirror-like and red. The right is rough and green.
    let colors = [255, 0, 0, 255, 0, 255, 0, 255];
    let surface = [0, 15, 255, 255, 0, 26, 255, 255];
    let (atlas, ready) = pbr::Atlas::upload(
        &ctx,
        [([2, 1], colors.as_slice()), ([2, 1], surface.as_slice())],
    )?;
    ready.wait()?;
    let map = |image| pbr::Map {
        image,
        uv: 0,
        address: [tileink::scene3d::AddressMode::Repeat; 2],
        nearest: true,
        minification: pbr::Minification::Linear,
        offset: [0.; 2],
        scale: [1.; 2],
        rotation: 0.,
    };
    let mut metal = pbr::Material {
        metallic: 1.,
        roughness: 1.,
        ..matte()
    };
    metal.maps[pbr::Slot::Base as usize] = Some(map(0));
    metal.maps[pbr::Slot::Surface as usize] = Some(map(1));
    let vv = vertices().map(|mut v| {
        v.uv = [v.position[0] * 0.125 + 0.5, 0.5];
        v
    });
    let mesh = Mesh::with_software_queries(&ctx, &vv, QUAD, None)?;
    let chain = LodChain::new(&mesh);
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &[metal],
        instances: &[pbr::Instance {
            geometry: &chain,
            material: 0,
            motion_id: 1,
            model: Mat4::IDENTITY,
        }],
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    let mut renderer = Renderer::new(&ctx);
    let settings = Settings {
        environment: [1.; 3],
        specular: Denoiser::Spatial,
        reflections: Some(Reflections {
            min_rate: 1.,
            ..Default::default()
        }),
        ..direct_only()
    };
    // Exercise tiled fetches and the fallback in the final partial group.
    for height in [32, 10] {
        let target = ctx.create_texture(32, height)?;
        renderer
            .render(&scene, &target, View::default(), settings, &[])?
            .wait()?;
        let pixels = device.read_f32(renderer.linear().unwrap())?;
        let middle = 8 * 32 + 16;
        let a = pixels[middle - 1];
        let b = pixels[middle];
        assert!(
            a[0] > 0.9 && a[1] < 0.01 && b[0] < 0.01 && b[1] > 0.9,
            "{a:?} {b:?}"
        );
    }
    Ok(())
}

#[test]
fn hybrid_tsr_reduces_stochastic_light_noise_but_tracks_changes_to_the_key() -> Result<()> {
    let ctx = graphics::context()?;
    let device = SamplingDevice::new(&ctx);
    let (atlas, ready) = pbr::Atlas::upload(&ctx, [])?;
    ready.wait()?;
    let mesh = Mesh::with_software_queries(&ctx, &vertices(), QUAD, None)?;
    let chain = LodChain::new(&mesh);
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &[matte()],
        instances: &[pbr::Instance {
            geometry: &chain,
            material: 0,
            motion_id: 1,
            model: Mat4::IDENTITY,
        }],
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    let target = ctx.create_texture(80, 64)?;
    let mut renderer = Renderer::new(&ctx);
    let mut cfg = Settings {
        direct: Direct {
            key: KeyLight::None,
            candidates: 1,
            neighbors: 0,
            history: 0,
            ..Direct::default()
        },
        anti_aliasing: AntiAliasing::Tsr,
        tsr_scale: 1.,
        ..direct_only()
    };
    let lamp = |rgb: [f32; 3]| {
        Light::new(
            LightKind::Directional {
                direction: [0., 0., -1.],
            },
            rgb.map(|v| v * std::f32::consts::PI),
        )
    };
    // Their sum is white. A single importance draw from two different
    // spectra produces chromatic noise even on this flat white receiver.
    let lights = [lamp([0.65, 0.5, 0.35]), lamp([0.35, 0.5, 0.65])];
    let mut previous = Vec::<f32>::new();
    let mut startup_error = 0.;
    let mut step = 0.;
    let mut error = 0.;
    for frame in 0..64 {
        renderer
            .render(&scene, &target, View::default(), cfg, &lights)?
            .wait()?;
        let pixels = device.read_f32(renderer.linear().unwrap())?;
        let current: Vec<f32> = pixels.as_chunks::<80>().0[16..48]
            .iter()
            .flat_map(|row| &row[16..64])
            .map(|p| p[0] - p[2])
            .collect();
        if frame == 7 {
            // A stable but noisy first sample should not dominate startup
            // merely because the camera has never moved.
            startup_error = current.iter().map(|v| v.abs()).sum::<f32>() / current.len() as f32;
        }
        if frame >= 32 {
            for (&a, &b) in current.iter().zip(&previous) {
                step += (a - b).abs();
                error += a.abs();
            }
        }
        previous = current;
    }
    let count = (32 * previous.len()) as f32;
    let (step, error) = (step / count, error / count);
    eprintln!("TSR chroma frame difference {step}, error {error}, startup {startup_error}");
    cfg.direct.key = KeyLight::Directional(0);
    // Changing the separate key keeps the same receiver and valid history.
    // A change at constant luma must not leave the old color on that plane.
    for (i, rgb) in [[1.; 3], [0.875, 1., 1.125], [0.8, 0.8, 0.8], [0.; 3]]
        .into_iter()
        .enumerate()
    {
        renderer
            .render(&scene, &target, View::default(), cfg, &[lamp(rgb)])?
            .wait()?;
        if i > 0 {
            assert!(renderer.report().unwrap().history_valid);
        }
        let pixels = device.read_f32(renderer.linear().unwrap())?;
        for pixel in pixels.as_chunks::<80>().0[16..48]
            .iter()
            .flat_map(|row| &row[16..64])
        {
            for c in 0..3 {
                assert!(
                    (pixel[c] - rgb[c]).abs() < 0.005,
                    "stale key {pixel:?} vs {rgb:?}"
                );
            }
        }
    }
    assert!(
        startup_error < 0.3,
        "persistent startup noise {startup_error}"
    );
    assert!(
        step < 0.03 && error < 0.14,
        "TSR chroma frame difference {step}, error {error}"
    );
    Ok(())
}

#[test]
fn hybrid_tsr_retains_partial_coverage_across_jitter() -> Result<()> {
    let ctx = graphics::context()?;
    let device = SamplingDevice::new(&ctx);
    let (atlas, ready) = pbr::Atlas::upload(&ctx, [])?;
    ready.wait()?;
    let mesh = Mesh::with_software_queries(&ctx, &vertices(), QUAD, None)?;
    let chain = LodChain::new(&mesh);
    // A dark slanted wire periodically misses individual sample centers.
    // The lit backing is static, and the wire cannot cast a second shadow.
    let instances = [
        pbr::Instance {
            geometry: &chain,
            material: 0,
            motion_id: 1,
            model: Mat4::IDENTITY,
        },
        pbr::Instance {
            geometry: &chain,
            material: 1,
            motion_id: 2,
            model: Mat4::from_translation(Vec3::Z * 0.4)
                * Mat4::from_rotation_z(0.23)
                * Mat4::from_scale(Vec3::new(0.003, 0.6, 1.)),
        },
    ];
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &[
            matte(),
            pbr::Material {
                color: [0.02, 0.02, 0.02, 1.],
                ray_visibility: pbr::RayVisibility::CameraOnly,
                ..matte()
            },
        ],
        instances: &instances,
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    let target = ctx.create_texture(128, 96)?;
    let config = Settings {
        anti_aliasing: AntiAliasing::Tsr,
        tsr_scale: 1.,
        ..direct_only()
    };
    let mut renderer = Renderer::new(&ctx);
    let mut previous = Vec::<f32>::new();
    let mut delta = 0.;
    let mut coverage = 0.;
    for frame in 0..24 {
        renderer
            .render(&scene, &target, View::default(), config, &[sun()])?
            .wait()?;
        let pixels = device.read_f32(renderer.linear().unwrap())?;
        let current: Vec<_> = pixels.as_chunks::<128>().0[16..80]
            .iter()
            .flat_map(|row| &row[48..80])
            .map(|rgb| (1. - rgb[1]).clamp(0., 1.))
            .collect();
        if frame >= 8 {
            delta += current
                .iter()
                .zip(&previous)
                .map(|(a, b)| (a - b).abs())
                .sum::<f32>();
            coverage += current.iter().sum::<f32>();
        }
        previous = current;
    }
    let width = coverage / (64. * 16.);
    let change = delta / coverage;
    assert!(
        (0.25..1.25).contains(&width) && change < 0.5,
        "wire width {width}, relative frame difference {change}"
    );
    Ok(())
}

#[test]
fn hybrid_tsr_and_native_aa_are_exclusive_and_reset_after_a_cut() -> Result<()> {
    let ctx = graphics::context()?;
    let d = SamplingDevice::new(&ctx);
    let (atlas, ready) = pbr::Atlas::upload(&ctx, [])?;
    ready.wait()?;
    let mesh = Mesh::with_software_queries(&ctx, &vertices(), QUAD, None)?;
    let chain = LodChain::new(&mesh);
    // A slanted band has a known center line in output pixels at any
    // shading resolution. The other bands span about 1, 2, 4 and 8 pixels.
    let tilt = 0.24_f32;
    let band = |motion_id, x, radius: f32| pbr::Instance {
        geometry: &chain,
        material: 1,
        motion_id,
        model: Mat4::from_translation(Vec3::new(x, 0., 0.2))
            * Mat4::from_rotation_z(tilt)
            * Mat4::from_scale(Vec3::new(radius * 0.25, 0.6, 1.)),
    };
    let instances = [
        pbr::Instance {
            geometry: &chain,
            material: 0,
            motion_id: 1,
            model: Mat4::IDENTITY,
        },
        band(2, -1., 0.25),
        band(3, 0.55, 0.013),
        band(4, 0.77, 0.025),
        band(5, 1.02, 0.05),
        band(6, 1.33, 0.1),
    ];
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &[
            pbr::Material {
                color: [0.25, 0.5, 1., 1.],
                ..matte()
            },
            pbr::Material {
                color: [0.03, 0.04, 0.05, 1.],
                ray_visibility: pbr::RayVisibility::CameraOnly,
                ..matte()
            },
        ],
        instances: &instances,
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    let mut renderer = Renderer::new(&ctx);
    let size = [160, 128];
    let target = ctx.create_texture(size[0], size[1])?;
    use AntiAliasing::SuperResolution as Vendor;
    let mut generation = 0;
    for mode in [
        AntiAliasing::Tsr,
        Vendor(Sr::Dlaa),
        Vendor(Sr::FsrNative),
        Vendor(Sr::Quality),
        Vendor(Sr::FsrQuality),
        Vendor(Sr::Balanced),
        Vendor(Sr::FsrBalanced),
        Vendor(Sr::Performance),
        Vendor(Sr::FsrPerformance),
        AntiAliasing::Off,
    ] {
        let capable = match mode {
            Vendor(Sr::Dlaa) => ctx.supports_dlaa(),
            Vendor(sr) if sr.fsr() => ctx.supports_fsr(),
            Vendor(_) => ctx.supports_dlss_super_resolution(),
            _ => true,
        };
        if matches!(mode, Vendor(_)) {
            match std::env::var("TILEINK_REQUIRE_NATIVE_AA").as_deref() {
                Ok("1") => assert!(capable, "missing requested AA {mode:?}"),
                Ok("0") => assert!(!capable, "unexpected installed AA {mode:?}"),
                _ => {}
            }
        }
        let mut settings = Settings {
            anti_aliasing: mode,
            tsr_scale: 0.707,
            ..direct_only()
        };
        for index in 0..3 {
            // At each mode switch retain the previous camera generation.
            // A cut must not mask a failure to invalidate the preset history.
            if index == 2 {
                generation += 1;
            }
            settings.generation = generation;
            let view = View {
                camera: Mat4::from_translation(Vec3::new(index as f32 * 0.025, 0., -3.)),
                ..View::default()
            };
            renderer
                .render(&scene, &target, view, settings, &[sun()])?
                .wait()?;
            let status = renderer.report().unwrap();
            if index == 0 {
                eprintln!("{mode:?} available {capable}: {status:?}");
            }
            assert_eq!(status.output_size, size);
            let input = status.shading_size;
            match mode {
                AntiAliasing::Tsr => assert_eq!(input, [114, 91]),
                _ if !capable => assert_eq!(input, size),
                Vendor(Sr::FsrQuality) => assert_eq!(input, [106, 85]),
                Vendor(Sr::FsrBalanced) => assert_eq!(input, [94, 75]),
                Vendor(Sr::FsrPerformance) => assert_eq!(input, [80, 64]),
                Vendor(Sr::Quality | Sr::Balanced | Sr::Performance)
                    if status.anti_aliasing == mode =>
                {
                    assert!(input.iter().zip(size).all(|(&a, b)| a > 0 && a < b));
                }
                _ => assert_eq!(input, size),
            }
            if matches!(status.anti_aliasing,Vendor(sr) if sr.fsr()) {
                if let Ok(expected) = std::env::var("TILEINK_REQUIRE_FSR_VERSION") {
                    assert_eq!(
                        status.fsr_version.map(|[a, b, c]| format!("{a}.{b}.{c}")),
                        Some(expected)
                    );
                }
            } else {
                assert!(status.fsr_version.is_none());
            }
            assert_eq!(status.history_valid, index == 1, "{mode:?} {index}");
            if !capable {
                assert_eq!(status.anti_aliasing, AntiAliasing::Tsr);
            } else if matches!(mode, AntiAliasing::Tsr | AntiAliasing::Off)
                || std::env::var_os("TILEINK_REQUIRE_NATIVE_AA").is_some()
            {
                assert_eq!(status.anti_aliasing, mode);
            } else {
                assert!(status.anti_aliasing == mode || status.anti_aliasing == AntiAliasing::Tsr);
            }
            let pixels = d.read_f32(renderer.linear().unwrap())?;
            assert_eq!(pixels.len(), 160 * 128);
            assert!(pixels.iter().flatten().all(|v| v.is_finite()));
            if index == 1 {
                capture(&target, size, &format!("aa-{mode:?}"))?;
            }
            // Both samples lie on the unobstructed background throughout the pan.
            for sample in [64 * 160 + 80, 20 * 160 + 146] {
                let c = pixels[sample];
                for (a, b) in c.into_iter().zip([0.25, 0.5, 1., 1.]) {
                    assert!(
                        (a - b).abs()
                            < if matches!(
                                status.anti_aliasing,
                                AntiAliasing::Tsr | AntiAliasing::Off
                            ) {
                                0.002
                            } else {
                                0.06
                            },
                        "bad HDR {mode:?} at {index} sample {sample} {c:?}"
                    );
                }
            }
            // Track silhouettes without depending on a vendor's edge filter.
            // Average over rows to separate jitter from registration errors.
            let focal = 64. / (0.5 * view.vertical_fov).tan();
            let center = 80. + (view.camera.w_axis.x - 1.) * focal / 2.8;
            let mut sum = 0.;
            let mut area = 0.;
            let mut lines = 0.;
            for (y, row) in pixels
                .as_chunks::<160>()
                .0
                .iter()
                .enumerate()
                .skip(24)
                .take(80)
            {
                let mid = center + (y as f32 + 0.5 - 64.) * tilt.tan();
                let coverage = |b: f32| ((1. - b) / 0.95).clamp(0., 1.);
                for (x, c) in row[..73].iter().enumerate() {
                    let weight = coverage(c[2]);
                    sum += (x as f32 + 0.5 - mid) * weight;
                    area += weight;
                }
                lines += row[85..].iter().map(|c| coverage(c[2])).sum::<f32>();
            }
            assert!(
                (area / 80. - 0.5 * focal / (2.8 * tilt.cos())).abs() < 2.
                    && (sum / area).abs() < 1.5,
                "band registration {mode:?} frame {index}: width {}, offset {}",
                area / 80.,
                sum / area
            );
            assert!(
                (11.0..19.0).contains(&(lines / 80.)),
                "thin coverage {mode:?} frame {index}: {}",
                lines / 80.
            );
        }
    }
    renderer.reset();
    assert!(renderer.report().is_none() && renderer.linear().is_none());
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn hybrid_diffuse_filters_reduce_reservoir_noise_without_bleeding_base_color() -> Result<()> {
    let ctx = graphics::context()?;
    let dev = SamplingDevice::new(&ctx);
    let (atlas, ready) = pbr::Atlas::upload(&ctx, [])?;
    ready.wait()?;
    let mesh = Mesh::with_software_queries(&ctx, &vertices(), QUAD, None)?;
    let chain = LodChain::new(&mesh);
    let materials = [
        pbr::Material {
            color: [1., 0., 1., 1.],
            ..matte()
        },
        pbr::Material {
            color: [0., 1., 1., 1.],
            ..colored([0.125, 0., 0.])
        },
    ];
    let instances = [0, 1].map(|i| pbr::Instance {
        geometry: &chain,
        motion_id: 1 + i as u64,
        material: i,
        model: Mat4::from_translation(Vec3::new(if i == 0 { -4. } else { 4. }, 0., 0.)),
    });
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &materials,
        instances: &instances,
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    // One uncorrelated draw per pixel. Both lights arrive along the normal,
    // so the analytic Lambertian reference is exactly the sum divided by pi.
    let lights = [[1., 0., 0.25], [0., 1., 0.75]].map(|rgb| {
        Light::new(
            LightKind::Directional {
                direction: [0., 0., -1.],
            },
            rgb.map(|v| v * std::f32::consts::PI),
        )
    });
    let target = ctx.create_texture(128, 80)?;
    let mut renderer = Renderer::new(&ctx);
    let mut cfg = Settings {
        direct: Direct {
            key: KeyLight::None,
            candidates: 1,
            history: 0,
            neighbors: 0,
            ..Direct::default()
        },
        ..direct_only()
    };
    let mut raw = None;
    let mut raw_error = 0.;
    let default_filter = Settings::default();
    for (mode, filter) in [
        (Denoiser::Off, NrdDiffuse::Relax),
        (Denoiser::Spatial, NrdDiffuse::Relax),
        (Denoiser::Nrd, NrdDiffuse::Relax),
        (default_filter.diffuse, default_filter.diffuse_filter),
        (Denoiser::Off, NrdDiffuse::Relax),
    ] {
        cfg.diffuse = mode;
        cfg.diffuse_filter = filter;
        for frame in 0..5 {
            renderer
                .render(&scene, &target, View::default(), cfg, &lights)?
                .wait()?;
            let report = renderer.report().unwrap();
            assert_eq!(report.history_valid, frame > 0);
            let request = match filter {
                NrdDiffuse::Relax => "TILEINK_REQUIRE_RELAX",
                NrdDiffuse::Reblur => "TILEINK_REQUIRE_REBLUR_DIFFUSE",
            };
            let expected = match (mode, std::env::var(request).as_deref()) {
                (Denoiser::Nrd, Ok("0")) => Denoiser::Spatial,
                (Denoiser::Nrd, Ok("1")) => Denoiser::Nrd,
                (Denoiser::Nrd, _) => {
                    assert_ne!(report.diffuse, Denoiser::Off);
                    report.diffuse
                }
                _ => mode,
            };
            assert_eq!(report.diffuse, expected);
            assert_eq!(
                report.diffuse_filter,
                (expected == Denoiser::Nrd).then_some(filter)
            );
        }
        let pixels = dev.read_f32(renderer.linear().unwrap())?;
        assert!(pixels.iter().flatten().all(|v| v.is_finite()));
        let mut error = 0.;
        let mut sum = [0.; 2];
        let mut counts = [0.; 2];
        for row in &pixels.as_chunks::<128>().0[16..64] {
            for (x, pixel) in row.iter().enumerate().take(108).skip(20) {
                let side = usize::from(x >= 64);
                // Even the texel next to the seam must retain its own unlit channel.
                let unlit = if side == 0 {
                    pixel[1]
                } else {
                    pixel[0] - 0.125
                };
                assert!(
                    unlit.abs() < 0.002,
                    "{mode:?} mixed colors at {x}: {pixel:?}"
                );
                error += (pixel[side] - 1.).abs();
                sum[side] += pixel[side];
                counts[side] += 1.;
            }
        }
        error /= counts[0] + counts[1];
        let mean = [sum[0] / counts[0], sum[1] / counts[1]];
        eprintln!("Diffuse {mode:?} {filter:?} mean {mean:?}, MAE {error}");
        assert!(mean.into_iter().all(|v| (v - 1.).abs() < 0.12));
        if mode == Denoiser::Off {
            if let Some(first) = &raw {
                assert_eq!(first, &pixels);
            } else {
                raw_error = error;
                raw = Some(pixels);
            }
        } else {
            assert!(
                raw_error > 0.3 && error < raw_error * 0.6,
                "{mode:?} {error} vs {raw_error}"
            );
        }
    }
    cfg.diffuse = Denoiser::Nrd;
    // Exercise the parameter path with exactly the same draw. Isolating
    // the spatial radius must affect noise without a new light or camera.
    let mut draw = |cfg: Settings| -> Result<_> {
        renderer
            .render(&scene, &target, View::default(), cfg, &lights)?
            .wait()?;
        let report = renderer.report().unwrap();
        let pixels = dev.read_f32(renderer.linear().unwrap())?;
        assert!(pixels.iter().flatten().all(|v| v.is_finite()));
        let difference = pixels.as_chunks::<128>().0[16..64]
            .iter()
            .flat_map(|row| row[20..60].iter().chain(&row[68..108]))
            .map(|v| (v[2] - 1.).abs())
            .sum::<f32>();
        Ok((report, difference))
    };
    cfg.diffuse = Denoiser::Spatial;
    cfg.filters.direct.radius = 1;
    let (short, near) = draw(cfg)?;
    assert!(!short.history_valid && draw(cfg)?.0.history_valid);
    cfg.filters.direct.radius = 5;
    cfg.filters.direct.falloff = 0.04;
    let (wide, far) = draw(cfg)?;
    assert!(
        !wide.history_valid && far < near * 0.8,
        "direct filter {near} -> {far}"
    );

    cfg.diffuse = Denoiser::Nrd;
    cfg.filters.nrd.relax.iterations = 2;
    cfg.filters.nrd.relax.anti_firefly = false;
    cfg.filters.nrd.common.frame_time_ms = 16.;
    let (active, smooth) = draw(cfg)?;
    if std::env::var("TILEINK_REQUIRE_NRD_CONTROLS").as_deref() == Ok("1") {
        assert_eq!(active.diffuse, Denoiser::Nrd);
    }
    cfg.filters.nrd.common.split_screen = 1.;
    let (split, noisy) = draw(cfg)?;
    assert!(!split.history_valid);
    if active.diffuse == Denoiser::Nrd {
        // The SDK's full-input split must skip its own denoising. Merely
        // changing constants in the native front end cannot pass this.
        assert!(noisy > smooth * 1.3, "RELAX split {smooth} -> {noisy}");
    } else {
        assert_eq!(active.diffuse, Denoiser::Spatial);
        assert_eq!(smooth, noisy);
    }
    cfg.filters.nrd.common.split_screen = 0.;
    cfg.filters.nrd.common.range = 1.;
    let (limited, outside) = draw(cfg)?;
    if limited.diffuse == Denoiser::Nrd {
        // A range exclusion keeps the original shader value. The SDK
        // split goes through FP16 input, so compare to the raw draw at
        // the same frame index instead of the next stochastic sample.
        let (unfiltered, original) = draw(Settings {
            diffuse: Denoiser::Off,
            ..cfg
        })?;
        assert_eq!(unfiltered.frame, limited.frame);
        assert_eq!(outside, original);
    }
    cfg.filters = FilterSettings::default();
    cfg.direct.key = KeyLight::FirstDirectional;
    // Remove all residual light. A designated key can still shade on its own.
    let dark = pbr::Scene {
        materials: &[matte(), matte()],
        ..scene
    };
    renderer
        .render(&dark, &target, View::default(), cfg, &[sun()])?
        .wait()?;
    assert_eq!(renderer.report().unwrap().diffuse, Denoiser::Off);
    renderer
        .render(&dark, &target, View::default(), cfg, &[])?
        .wait()?;
    assert_eq!(renderer.report().unwrap().diffuse, Denoiser::Off);
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn hybrid_independent_filters_preserve_fractional_shadow_reflection_and_aa() -> Result<()> {
    let ctx = graphics::context()?;
    let device = SamplingDevice::new(&ctx);
    let (atlas, ready) = pbr::Atlas::upload(&ctx, [])?;
    ready.wait()?;
    let mesh = Mesh::with_software_queries(&ctx, &vertices(), QUAD, None)?;
    let chain = LodChain::new(&mesh);
    let size = [160, 96];
    let target = ctx.create_texture(size[0], size[1])?;
    let blocker = pbr::Material {
        ray_visibility: pbr::RayVisibility::Secondary,
        ..matte()
    };
    let palette = [
        matte(),
        blocker.clone(),
        pbr::Material {
            color: [1., 1., 1., 0.35],
            blend: true,
            ..blocker
        },
        pbr::Material {
            metallic: 1.,
            roughness: 0.04,
            ..matte()
        },
        // A red-only secondary emitter also lights the floor through NEE.
        // Measure the white sun independently in green and reflection in red.
        pbr::Material {
            color: [0., 0., 0., 1.],
            ray_visibility: pbr::RayVisibility::Secondary,
            ..colored([1., 0., 0.])
        },
    ];
    let rect = |material: usize, x, z, half_width, half_height| pbr::Instance {
        geometry: &chain,
        motion_id: material as u64 + 1,
        material,
        model: Mat4::from_translation(Vec3::new(x, 0., z))
            * Mat4::from_scale(Vec3::new(half_width, half_height, 1.)),
    };
    let items = [
        rect(0, 0., 0., 1., 1.),
        rect(1, -1.6, 1., 0.13, 0.22),
        rect(2, 0., 1., 0.12, 0.22),
        rect(3, 1.6, 0.02, 0.18, 0.29),
        rect(4, 2.6, 1.8, 0.20, 0.24),
    ];
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &palette,
        instances: &items,
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 4,
    };
    let mut renderer = Renderer::new(&ctx);
    let mut cfg = Settings {
        reflections: Some(Reflections {
            max_roughness: 0.65,
            screen_steps: 0,
            ..Default::default()
        }),
        ..direct_only()
    };
    cfg.direct.angular_radius = 0.075;
    for (i, (shadows, specular, aa)) in [
        (Denoiser::Nrd, Denoiser::Off, AntiAliasing::Off),
        (Denoiser::Off, Denoiser::Nrd, AntiAliasing::Off),
        (
            Denoiser::Nrd,
            Denoiser::Nrd,
            AntiAliasing::SuperResolution(Sr::Dlaa),
        ),
        (Denoiser::Nrd, Denoiser::Nrd, AntiAliasing::Tsr),
        (Denoiser::Off, Denoiser::Off, AntiAliasing::Off),
    ]
    .into_iter()
    .enumerate()
    {
        cfg.shadows = shadows;
        cfg.specular = specular;
        cfg.diffuse = if shadows == Denoiser::Nrd && specular == Denoiser::Nrd {
            Denoiser::Nrd
        } else {
            Denoiser::Off
        };
        cfg.anti_aliasing = aa;
        for frame in 0..3 {
            renderer
                .render(&scene, &target, View::default(), cfg, &[sun()])?
                .wait()?;
            let report = renderer.report().unwrap();
            assert_eq!(report.history_valid, frame != 0);
            if cfg.diffuse != Denoiser::Off {
                assert_ne!(report.diffuse, Denoiser::Off);
            }
            for (requested, actual) in [(shadows, report.shadows), (specular, report.specular)] {
                if requested == Denoiser::Off {
                    assert_eq!(actual, Denoiser::Off);
                } else {
                    match std::env::var("TILEINK_REQUIRE_NRD").as_deref() {
                        Ok("1") => assert_eq!(actual, Denoiser::Nrd),
                        Ok("0") => assert_eq!(actual, Denoiser::Spatial),
                        _ => assert_ne!(actual, Denoiser::Off),
                    }
                }
            }
            let pixels = device.read_f32(renderer.linear().unwrap())?;
            let at = |x: usize| pixels[48 * 160 + x];
            if frame == 2 {
                eprintln!(
                    "Filters {:?}/{:?}, AA {:?}, lit {:?} dark {:?} partial {:?} mirror {:?}",
                    report.shadows,
                    report.specular,
                    report.anti_aliasing,
                    at(11),
                    at(36),
                    at(80),
                    at(124)
                );
            }
            assert!(pixels.iter().flatten().all(|v| v.is_finite()));
            assert!(
                at(11)[1] > 0.85 && at(36)[1] < 0.075,
                "sun visibility {i}/{frame} {:?} {:?}",
                at(11),
                at(36)
            );
            assert!(
                (at(80)[1] - 0.65).abs() < 0.045,
                "fractional visibility {i}/{frame} {:?}",
                at(80)
            );
            // An open penumbra next to a 35% blocker cannot be darker
            // than the blocker. Check every side as well as the center.
            for row in &pixels.as_chunks::<160>().0[12..85] {
                for px in &row[61..97] {
                    assert!(
                        px[1] > 0.56,
                        "false shadow around a transmitting layer {i}/{frame} {px:?}"
                    );
                }
            }
            let [r, g, b, _] = at(124);
            assert!(
                r > 0.77 && r < 1.25 && g < 0.27 && b < 0.15,
                "missing or double counted reflection {i}/{frame} {:?}",
                at(124)
            );
        }
        capture(&target, size, &format!("filters-{i}"))?;
    }
    // Switch live with the same G-buffer and exercise the non-default
    // encodings, limited histories and hit reconstruction on sparse rays.
    cfg.shadows = Denoiser::Nrd;
    cfg.specular = Denoiser::Nrd;
    cfg.diffuse = Denoiser::Nrd;
    cfg.filters.nrd.sigma.stabilization_frames = 0;
    cfg.filters.nrd.common.alternate_class = SurfaceClass::Metallic;
    cfg.filters.nrd.relax.material_floor = MaterialSeparation::All;
    cfg.filters.nrd.reblur = Reblur {
        distance_base: 1.,
        distance_depth: 0.25,
        distance_gloss: 5.,
        material_floor: MaterialSeparation::TransmissionAndThin,
        motion_only: true,
        anti_firefly: false,
        ..Reblur::default()
    };
    let mut rough = palette.clone();
    rough[3].roughness = 0.21;
    let rough_scene = pbr::Scene {
        materials: &rough,
        ..scene
    };
    cfg.reflections.as_mut().unwrap().min_rate = 0.25;
    for repair in [HitReconstruction::Area3x3, HitReconstruction::Area5x5] {
        cfg.filters.nrd.reblur.reconstruction = repair;
        for i in 0..2 {
            renderer
                .render(&rough_scene, &target, View::default(), cfg, &[sun()])?
                .wait()?;
            let report = renderer.report().unwrap();
            assert_eq!(report.history_valid, i > 0);
            if std::env::var("TILEINK_REQUIRE_NRD_CONTROLS").as_deref() == Ok("1") {
                assert_eq!(
                    [report.shadows, report.diffuse, report.specular],
                    [Denoiser::Nrd; 3]
                );
            }
            let image = device.read_f32(renderer.linear().unwrap())?;
            assert!(image.iter().flatten().all(|v| v.is_finite()));
            let sum: f32 = image.as_chunks::<160>().0[40..56]
                .iter()
                .flat_map(|row| row[120..129].iter())
                .map(|v| v[0])
                .sum();
            assert!(
                sum > 40.,
                "lost the reflected emitter with {repair:?}: {sum}"
            );
        }
    }
    ctx.check_validation()?;
    Ok(())
}

// D105. A luminous strip a short distance inside rough glass is seen
// through a narrower distribution than a reflection in the same pane.
#[test]
fn hybrid_frosted_emitter_keeps_its_transmitted_width() -> Result<()> {
    let ctx = graphics::context()?;
    let dev = SamplingDevice::new(&ctx);
    let (atlas, ready) = pbr::Atlas::upload(&ctx, [])?;
    ready.wait()?;
    let glass = interface_box(&ctx)?;
    let quad = Mesh::with_software_queries(&ctx, &vertices(), QUAD, None)?;
    let block = LodChain::new(&glass);
    let panel = LodChain::new(&quad);
    let materials = [
        pbr::Material {
            transmission: 1.,
            specular: 1.,
            ior: 1.5,
            thickness: 2.,
            roughness: 0.27,
            ..matte()
        },
        colored([0., 1., 0.]),
        colored([1., 0., 0.]),
    ];
    let instances = [
        pbr::Instance {
            geometry: &block,
            motion_id: 1,
            material: 0,
            model: Mat4::IDENTITY,
        },
        pbr::Instance {
            geometry: &panel,
            motion_id: 2,
            material: 1,
            model: Mat4::from_translation(0.55 * Vec3::Z)
                * Mat4::from_scale(Vec3::new(0.00675, 0.22, 1.)),
        },
        pbr::Instance {
            geometry: &panel,
            motion_id: 3,
            material: 2,
            model: Mat4::from_translation(4. * Vec3::Z),
        },
    ];
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &materials,
        instances: &instances,
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 4,
    };
    let view = View {
        camera: glam::camera::rh::view::look_to_mat4(3. * Vec3::Z, -Vec3::Z, Vec3::Y),
        vertical_fov: 0.5,
        ..View::default()
    };
    let target = ctx.create_texture(256, 128)?;
    // Check the original directional-only filter and the path that
    // also permits stratified camera transmission with indirect light.
    for (intersection, levels) in modes(&dev)
        .into_iter()
        .flat_map(|mode| [(mode, 0), (mode, 1)])
    {
        let mut raw = (0., 0.);
        for filter in [Denoiser::Off, Denoiser::Nrd] {
            let mut renderer = Renderer::new(&ctx);
            let settings = Settings {
                intersection,
                specular: filter,
                indirect: Cascades {
                    levels,
                    ..Default::default()
                },
                reflections: Some(Reflections {
                    screen_steps: 0,
                    transmission_layers: 1,
                    max_optical_bounces: std::num::NonZeroU32::new(1),
                    ..Default::default()
                }),
                environment: [0.; 3],
                ..direct_only()
            };
            for _ in 0..24 {
                renderer
                    .render(&scene, &target, view, settings, &[])?
                    .wait()?;
            }
            let pixels = dev.read_f32(renderer.linear().unwrap())?;
            let mut profile = [0.; 24];
            let mut red = 0.;
            for row in pixels.as_chunks::<256>().0.iter().skip(24).take(80) {
                for (i, pixel) in row[116..140].iter().enumerate() {
                    profile[i] += pixel[1] / 80.;
                    red += pixel[0] / (80. * 24.);
                }
            }
            let total = profile.iter().sum::<f32>();
            let core = profile[9..15].iter().sum::<f32>();
            // The apparent distance is about 2 + 0.45/1.5 metres, so
            // the 54 mm emitter covers 5.9 pixels before scattering.
            if filter == Denoiser::Off {
                assert!(
                    (4.8..6.8).contains(&total) && core > 0.7 * total,
                    "{intersection:?} unfiltered strip {profile:?}"
                );
                assert!((0.03..0.05).contains(&red));
                raw = (total, core / total);
            } else if renderer.report().unwrap().specular == Denoiser::Nrd {
                // Preserve at least half the signal and half the raw
                // concentration in the projected core of the strip.
                assert!(
                    total > 0.5 * raw.0 && core / total > 0.5 * raw.1 && red > 0.02,
                    "{intersection:?} red={red} strip={profile:?}"
                );
            }
        }
    }
    ctx.check_validation()?;
    Ok(())
}

/// A coplanar lamp lights a matte card by internal reflection in rough
/// glass. The receiver is almost flat in a narrow horizontal strip.
/// Measure signal and local differences on the still and moving view.
#[test]
fn hybrid_frosted_diffuse_receiver_keeps_smooth_indirect_light() -> Result<()> {
    let ctx = graphics::context()?;
    let dev = SamplingDevice::new(&ctx);
    let (atlas, ready) = pbr::Atlas::upload(&ctx, [])?;
    ready.wait()?;
    let glass = interface_box(&ctx)?;
    let quad = Mesh::with_software_queries(&ctx, &vertices(), QUAD, None)?;
    let block = LodChain::new(&glass);
    let panel = LodChain::new(&quad);
    let materials = [
        pbr::Material {
            transmission: 1.,
            specular: 1.,
            ior: 1.5,
            thickness: 2.,
            roughness: 0.24,
            ..matte()
        },
        matte(),
        pbr::Material {
            emissive: [1.; 3],
            emissive_strength: 5.,
            color: [0., 0., 0., 1.],
            ..matte()
        },
    ];
    let instances = [
        pbr::Instance {
            geometry: &block,
            motion_id: 1,
            material: 0,
            model: Mat4::IDENTITY,
        },
        pbr::Instance {
            geometry: &panel,
            motion_id: 2,
            material: 1,
            model: Mat4::from_translation(Vec3::new(0., -0.22, 0.8))
                * Mat4::from_scale(Vec3::new(0.21, 0.15, 1.)),
        },
        pbr::Instance {
            geometry: &panel,
            motion_id: 3,
            material: 2,
            model: Mat4::from_translation(Vec3::new(0., 0.73, 0.8))
                * Mat4::from_scale(Vec3::new(0.075, 0.044, 1.)),
        },
    ];
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &materials,
        instances: &instances,
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 4,
    };
    let target = ctx.create_texture(160, 96)?;
    for intersection in modes(&dev) {
        let mut renderer = Renderer::new(&ctx);
        let mut cfg = Settings {
            intersection,
            indirect: Cascades {
                levels: 1,
                capacity: 1024,
                ..Default::default()
            },
            specular: Denoiser::Nrd,
            diffuse: Denoiser::Nrd,
            reflections: Some(Reflections {
                screen_steps: 0,
                transmission_layers: 2,
                ..Default::default()
            }),
            environment: [0.; 3],
            ..direct_only()
        };
        cfg.filters.nrd.common.frame_time_ms = 16.;
        for frame in 0..36 {
            let eye = Vec3::new(0.015 * (frame - 29).max(0) as f32, 0., 3.);
            let view = View {
                camera: glam::camera::rh::view::look_to_mat4(eye, -Vec3::Z, Vec3::Y),
                vertical_fov: 0.5,
                ..View::default()
            };
            renderer.render(&scene, &target, view, cfg, &[])?.wait()?;
            if renderer.report().unwrap().specular != Denoiser::Nrd {
                assert!(std::env::var_os("TILEINK_REQUIRE_NRD_CONTROLS").is_none());
                break;
            }
            if frame != 29 && frame != 35 {
                continue;
            }
            let image = dev.read_f32(renderer.linear().unwrap())?;
            let mut energy = 0.;
            let mut changes = 0.;
            for row in &image.as_chunks::<160>().0[39..57] {
                for pair in row[56..105].windows(2) {
                    energy += pair[0][0];
                    changes += (pair[1][0] - pair[0][0]).abs();
                }
            }
            let mean = energy / (18. * 48.);
            let normalized = changes / energy;
            // Reject both a black receiver and visible grain on a
            // continuous, single-material patch (D106).
            assert!(
                (0.06..0.25).contains(&mean) && normalized < 0.015,
                "{intersection:?} frame {frame} mean {mean} relative difference {normalized}"
            );
        }
    }
    ctx.check_validation()?;
    Ok(())
}

/// A coplanar receiver and source have no direct form factor. A perfect
/// mirror makes the source visible to the receiver at twice the separation.
/// Check both legs and the finite mirror, without final anti-aliasing.
#[test]
fn hybrid_mirror_lights_a_diffuse_receiver_from_a_small_mesh() -> Result<()> {
    let ctx = graphics::context()?;
    let dev = SamplingDevice::new(&ctx);
    let (atlas, ready) = pbr::Atlas::upload(&ctx, [])?;
    ready.wait()?;
    let mesh = Mesh::with_software_queries(&ctx, &vertices(), QUAD, None)?;
    let chain = LodChain::new(&mesh);
    let materials = [
        pbr::Material {
            roughness: 0.,
            metallic: 1.,
            ..matte()
        },
        matte(),
        pbr::Material {
            emissive: [1., 0., 0.],
            emissive_strength: 500.,
            color: [0., 0., 0., 1.],
            ..matte()
        },
        pbr::Material {
            color: [0., 0., 0., 1.],
            ..matte()
        },
    ];
    let target = ctx.create_texture(128, 96)?;
    let panel = |material, y, z, size: f32| pbr::Instance {
        geometry: &chain,
        material,
        motion_id: 1 + material as u64,
        model: Mat4::from_translation(Vec3::new(0., y, z))
            * Mat4::from_scale(Vec3::splat(size / 8.)),
    };
    for intersection in modes(&dev) {
        let mut cfg = Settings {
            intersection,
            indirect: Cascades {
                levels: 1,
                capacity: 1024,
                ..Default::default()
            },
            specular: Denoiser::Nrd,
            diffuse: Denoiser::Nrd,
            reflections: Some(Reflections {
                screen_steps: 0,
                ..Default::default()
            }),
            ..direct_only()
        };
        cfg.filters.nrd.common.split_screen = 1.;
        for (mirror, blocked) in [(8., false), (8., true), (0.8, false), (24., false)] {
            let mut renderer = Renderer::new(&ctx);
            let large = mirror > 20.;
            let instances = [
                panel(0, 0., 0., mirror),
                panel(1, 0., 9., 2.7),
                if large {
                    panel(2, 7.8, 9., 12.)
                } else {
                    panel(2, 1.8, 9., 0.6)
                },
                panel(3, if blocked { 1.5 } else { 30. }, 6., 1.),
            ];
            let scene = pbr::Scene {
                atlas: &atlas,
                materials: &materials,
                instances: &instances,
                msaa: Msaa::Off,
                max_error_pixels: 0.,
                max_transparent_layers: 1,
            };
            renderer
                .render(&scene, &target, View::default(), cfg, &[])?
                .wait()?;
            if renderer.report().unwrap().diffuse != Denoiser::Nrd {
                assert!(std::env::var_os("TILEINK_REQUIRE_NRD_CONTROLS").is_none());
                continue;
            }
            let img = dev.read_f32(renderer.linear().unwrap())?;
            let h = if large { 6 } else { 2 };
            let integral = img.as_chunks::<128>().0[48 - h..48 + h]
                .iter()
                .flat_map(|row| &row[64 - h..64 + h])
                .map(|p| p[0])
                .sum::<f32>();
            let mean = integral / (4 * h * h) as f32;
            if blocked || mirror < 1. {
                assert!(mean < 0.002, "{intersection:?} {mirror} {blocked}: {mean}");
            } else if large {
                // Projected solid angle integral of the unfolded rectangle,
                // x in [-6, 6], y in [1.8, 13.8]. Enough area for the
                // ordinary cosine walk to double count a missing partition.
                let mut reference = 0.;
                for y in 0..48 {
                    for x in 0..48 {
                        let u = (x as f32 + 0.5) * 0.25 - 6.;
                        let v = (y as f32 + 0.5) * 0.25 + 1.8;
                        reference += 500. * 0.25 * 0.25 * 324.
                            / (std::f32::consts::PI * (324. + u * u + v * v).powi(2));
                    }
                }
                assert!(
                    (mean - reference).abs() < 0.15 * reference,
                    "{intersection:?}: {mean} vs {reference}"
                );
            } else {
                // Near-axis projected solid angle of the unfolded emitter.
                let expected =
                    500. * 0.36 / (std::f32::consts::PI * 18f32.powi(2) * 1.01f32.powi(2));
                assert!(
                    (mean - expected).abs() < 0.1 * expected,
                    "{intersection:?} {mean} vs {expected}"
                );
            }
        }
    }
    ctx.check_validation()?;
    Ok(())
}

/// The receiving plane is never a blocker, even with binary visibility
/// and enough distance for hit reconstruction to lose precision. A second
/// surface 50 microns in front of it must still cast its perforated shadow.
#[test]
fn hybrid_cutout_light_segments_reject_only_the_departure() -> Result<()> {
    let ctx = graphics::context()?;
    let device = SamplingDevice::new(&ctx);
    if !pbr::BlockFormat::Bc7.supported(&ctx) {
        return Ok(());
    }
    let atlas = super::cutouts::alpha_atlas(&ctx, false)?;
    let base = Mesh::with_software_queries(&ctx, &vertices(), QUAD, None)?;
    let (points, indices) = super::cutouts::tiled_vertices();
    let tiles = Mesh::with_software_queries(&ctx, &points, &indices, None)?;
    let mut mask = super::cutouts::repeated_mask();
    mask.cutoff = Some(0.5);
    mask.ray_visibility = pbr::RayVisibility::Secondary;
    let materials = [matte(), mask];
    let base = LodChain::new(&base);
    let tiles = LodChain::new(&tiles);
    let (w, h) = (128, 80);
    let target = ctx.create_texture(w, h)?;
    let view = View {
        camera: Mat4::from_translation(-6.4 * Vec3::Z),
        vertical_fov: 0.62,
        ..View::default()
    };
    let point = Light::new(
        LightKind::Point {
            position: [0., 0., 3.],
        },
        [40.; 3],
    );
    for intersection in modes(&device) {
        let mut renderer = Renderer::new(&ctx);
        let settings = Settings {
            intersection,
            ..direct_only()
        };
        for light in [point, sun()] {
            for blocked in [false, true] {
                let receiver = 0.14;
                let instances = [
                    pbr::Instance {
                        motion_id: 1,
                        geometry: &base,
                        material: 0,
                        model: Mat4::from_translation(receiver * Vec3::Z),
                    },
                    pbr::Instance {
                        motion_id: 2,
                        geometry: &tiles,
                        material: 1,
                        model: Mat4::from_translation(Vec3::new(
                            if blocked { 0. } else { 40. },
                            0.,
                            receiver + 0.00005,
                        )),
                    },
                ];
                let scene = pbr::Scene {
                    atlas: &atlas,
                    materials: &materials,
                    instances: &instances,
                    msaa: Msaa::Off,
                    max_error_pixels: 0.,
                    max_transparent_layers: 1,
                };
                renderer
                    .render(&scene, &target, view, settings, &[light])?
                    .wait()?;
                let pixels = device.read_f32(renderer.linear().unwrap())?;
                for row in pixels.chunks_exact(w as usize) {
                    for (x, p) in row.iter().enumerate() {
                        let in_shadow = blocked && x >= row.len() / 2;
                        assert!(
                            if in_shadow { p[0] < 0.001 } else { p[0] > 0.15 },
                            "{intersection:?} {:?} x={x} blocked={blocked} {p:?}",
                            light.kind
                        );
                    }
                }
            }
        }
    }
    Ok(())
}

#[test]
fn hybrid_terminal_delta_has_finite_energy_and_keeps_the_lamp() -> Result<()> {
    let ctx = graphics::context()?;
    let dev = SamplingDevice::new(&ctx);
    let (atlas, ready) = pbr::Atlas::upload(&ctx, [])?;
    ready.wait()?;
    let mesh = Mesh::with_software_queries(&ctx, &vertices(), QUAD, None)?;
    let chain = LodChain::new(&mesh);
    let secondary = pbr::RayVisibility::Secondary;
    let materials = [
        pbr::Material {
            roughness: 1.,
            ray_visibility: pbr::RayVisibility::CameraOnly,
            ..matte()
        },
        pbr::Material {
            metallic: 1.,
            roughness: 0.,
            ray_visibility: secondary,
            ..matte()
        },
        pbr::Material {
            color: [0., 0., 0., 1.],
            emissive: [1., 0., 0.],
            emissive_strength: 1.,
            ray_visibility: secondary,
            ..matte()
        },
        pbr::Material {
            color: [0., 0., 0., 1.],
            ray_visibility: secondary,
            ..matte()
        },
    ];
    let card = |motion_id, material, x, z, w, h| pbr::Instance {
        motion_id,
        material,
        geometry: &chain,
        model: Mat4::from_translation(Vec3::new(x, 0., z))
            * Mat4::from_scale(Vec3::new(w, h, 8.) / 8.),
    };
    // Only the third turn (+1, -1, +1) sees the lamp. On the way to
    // the first mirror the bar blocks slopes in [0.7, 1.15], including
    // both shorter connections (unfolded lengths 2.8 and 3.2).
    let instances = [
        card(1, 0, 0., 0., 8., 8.),
        card(2, 1, 0., 1., 8., 8.),
        card(3, 1, 0., -1., 8., 8.),
        card(4, 2, 2.8, -0.8, 0.6, 3.),
        card(5, 3, 0.37, 0.4, 0.18, 8.),
    ];
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &materials,
        instances: &instances,
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    let target = ctx.create_texture(256, 256)?;
    // Integrate the unit emitter's projected solid angle at distance 6.8.
    let edge = |x: f32, y: f32| {
        let a = x.hypot(6.8);
        (x / a) * (y / a).atan()
    };
    let corner = |x| edge(x, 1.5) + edge(1.5, x);
    let expected = (corner(3.1) - corner(2.5)) / std::f32::consts::PI;
    for intersection in modes(&dev) {
        let mut renderer = Renderer::new(&ctx);
        let mut cfg = Settings {
            intersection,
            indirect: Cascades {
                levels: 1,
                directions: 4,
                capacity: 4096,
                spacing: 0.2,
            },
            reflections: Some(Reflections {
                screen_steps: 0,
                min_rate: 1.,
                ..Default::default()
            }),
            diffuse: Denoiser::Nrd,
            ..direct_only()
        };
        cfg.filters.nrd.common.split_screen = 1.;
        let view = View {
            vertical_fov: 0.002,
            ..View::default()
        };
        renderer.render(&scene, &target, view, cfg, &[])?.wait()?;
        if renderer.report().unwrap().diffuse != Denoiser::Nrd {
            assert_ne!(
                std::env::var("TILEINK_REQUIRE_NRD_CONTROLS").as_deref(),
                Ok("1")
            );
            continue;
        }
        let samples = dev.read_f32(renderer.linear().unwrap())?;
        let mean = samples.iter().map(|p| p[0]).sum::<f32>() / samples.len() as f32;
        let peak = samples.iter().map(|p| p[0]).fold(0., f32::max);
        assert!(
            (mean - expected).abs() < 0.002 && peak <= 1.001,
            "{intersection:?}: expected {expected}, mean {mean}, peak {peak}"
        );
    }
    ctx.check_validation()?;
    Ok(())
}

#[test]
fn hybrid_rotating_pose_retains_verified_receivers() -> Result<()> {
    use tileink::scene3d::deform::Stream;
    let Some((ctx, _)) = device()? else {
        return Ok(());
    };
    let (atlas, ready) = pbr::Atlas::upload(&ctx, [])?;
    ready.wait()?;
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let other = Mesh::new(&ctx, &vertices(), QUAD)?;
    let make = |x: f32| -> Result<_> {
        let v = vertices().map(|mut a| {
            a.position[0] += x * a.position[1];
            a
        });
        let (s, r) = Stream::from_evaluated_vertices(&ctx, &v)?;
        r.wait()?;
        Ok(s)
    };
    let poses = [make(0.)?, make(0.2)?, make(0.4)?];
    let target = ctx.create_texture(48, 32)?;
    let materials = [matte()];
    let mut renderer = Renderer::new(&ctx);
    let mut cfg = Settings {
        intersection: Intersection::Hardware,
        ..direct_only()
    };
    for (i, old, replace, cut, id, valid) in [
        (0, None, false, false, 1, false),
        (1, Some(0), false, false, 1, true),
        (2, Some(1), false, false, 1, true),
        (0, Some(1), false, false, 1, false),
        (2, None, false, false, 1, false),
        (1, Some(2), false, true, 1, false),
        (0, Some(1), false, false, 1, true),
        (2, Some(0), false, false, 1, false),
        (0, Some(2), true, false, 1, false),
        (2, Some(0), true, false, 2, false),
    ] {
        if i == 2 && old == Some(0) && !replace {
            poses[0].update_vertices(&vertices())?.wait()?;
        }
        cfg.generation += u64::from(cut);
        let chain = LodChain::new(if replace { &other } else { &mesh })
            .with_stream(&poses[i], old.map(|k| &poses[k]))?;
        let instances = [pbr::Instance {
            material: 0,
            motion_id: id,
            geometry: &chain,
            model: Mat4::IDENTITY,
        }];
        let scene = pbr::Scene {
            atlas: &atlas,
            materials: &materials,
            instances: &instances,
            msaa: Msaa::Off,
            max_error_pixels: 0.,
            max_transparent_layers: 1,
        };
        renderer
            .render(&scene, &target, View::default(), cfg, &[sun()])?
            .wait()?;
        let report = renderer.report().unwrap();
        assert_eq!(
            report.history_valid, valid,
            "pose {old:?} -> {i}, mesh changed {replace}, cut {cut}, id {id}, {report:?}"
        );
    }
    ctx.check_validation()?;
    Ok(())
}

/// Splitting or merging a shared pose invalidates packed vertex offsets
/// even if each draw names the right previous stream.
#[test]
fn hybrid_rotating_pose_checks_packed_aliases() -> Result<()> {
    use tileink::scene3d::deform::Stream;
    let Some((ctx, _)) = device()? else {
        return Ok(());
    };
    let (atlas, ready) = pbr::Atlas::upload(&ctx, [])?;
    ready.wait()?;
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let mut streams = Vec::new();
    for _ in 0..3 {
        let (pose, upload) = Stream::from_evaluated_vertices(&ctx, &vertices())?;
        upload.wait()?;
        streams.push(pose);
    }
    let target = ctx.create_texture(32, 24)?;
    let materials = [matte()];
    let mut renderer = Renderer::new(&ctx);
    let settings = Settings {
        intersection: Intersection::Hardware,
        ..direct_only()
    };
    let mut last: Option<[usize; 2]> = None;
    for (pair, valid) in [
        ([0, 0], false),
        ([1, 1], true),
        ([2, 0], false),
        ([1, 2], true),
        ([0, 0], false),
    ] {
        let chain = |i: usize| {
            LodChain::new(&mesh).with_stream(&streams[pair[i]], last.map(|p| &streams[p[i]]))
        };
        let chains = [chain(0)?, chain(1)?];
        let instances = [0, 1].map(|i| pbr::Instance {
            motion_id: i as u64 + 1,
            material: 0,
            geometry: &chains[i],
            model: Mat4::from_translation(Vec3::X * (i as f32 - 0.5))
                * Mat4::from_scale(Vec3::splat(0.1)),
        });
        let scene = pbr::Scene {
            atlas: &atlas,
            materials: &materials,
            instances: &instances,
            msaa: Msaa::Off,
            max_error_pixels: 0.,
            max_transparent_layers: 1,
        };
        renderer
            .render(&scene, &target, View::default(), settings, &[sun()])?
            .wait()?;
        assert_eq!(
            renderer.report().unwrap().history_valid,
            valid,
            "{last:?} -> {pair:?}"
        );
        last = Some(pair);
    }
    ctx.check_validation()?;
    Ok(())
}

/// A flat receiver slides in its plane and then turns by less than the
/// broad DI surface match. Only the turn invalidates its old shading.
#[test]
fn hybrid_rotating_pose_rejects_stale_lighting() -> Result<()> {
    use tileink::scene3d::deform::Stream;
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let (atlas, ready) = pbr::Atlas::upload(&ctx, [])?;
    ready.wait()?;
    let materials = [matte()];
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let target = ctx.create_texture(64, 48)?;
    let mut poses = Vec::new();
    let mut renderer = Renderer::new(&ctx);
    let settings = Settings {
        intersection: Intersection::Hardware,
        environment: [0.3; 3],
        view: ViewMode::Reuse,
        direct: Direct {
            neighbors: 0,
            ..Default::default()
        },
        ..direct_only()
    };
    for (index, (x, angle, accept)) in [
        (0., 0., false),
        (0.25, 0., true),
        (0., 0.15, false),
        (-0.25, 0.15, true),
    ]
    .into_iter()
    .enumerate()
    {
        let r = Mat4::from_rotation_y(angle);
        let v = vertices().map(|mut a| {
            a.position = (r.transform_point3(a.position.into()) + x * Vec3::X).to_array();
            a.normal = r.transform_vector3(Vec3::Z).to_array();
            a
        });
        let (stream, upload) = Stream::from_evaluated_vertices(&ctx, &v)?;
        upload.wait()?;
        poses.push(stream);
        let chain = LodChain::new(&mesh)
            .with_stream(&poses[index], index.checked_sub(1).map(|i| &poses[i]))?;
        let instances = [pbr::Instance {
            geometry: &chain,
            material: 0,
            motion_id: 1,
            model: Mat4::IDENTITY,
        }];
        let scene = pbr::Scene {
            atlas: &atlas,
            materials: &materials,
            instances: &instances,
            msaa: Msaa::Off,
            max_error_pixels: 0.,
            max_transparent_layers: 1,
        };
        renderer
            .render(&scene, &target, View::default(), settings, &[])?
            .wait()?;
        assert_eq!(renderer.report().unwrap().history_valid, index > 0);
        let usage = d.read_f32(renderer.linear().unwrap())?[24 * 64 + 32];
        assert!(
            usage[2] > 0. && (usage[0] > 0.) == accept,
            "frame {index}: {usage:?}"
        );
    }
    ctx.check_validation()?;
    Ok(())
}

/// A diffuse receiver sees a small lamp only via the x=1 side mirror.
/// Opening a straight view to the mirror but blocking its return leg must
/// not give any light, and neither should a blocker on the outward leg.
#[test]
fn hybrid_front_probe_samples_a_mirror_light_once() -> Result<()> {
    let Some((ctx, dev)) = device()? else {
        return Ok(());
    };
    let (atlas, ready) = pbr::Atlas::upload(&ctx, [])?;
    ready.wait()?;
    let mesh = Mesh::with_software_queries(&ctx, &vertices(), QUAD, None)?;
    let chain = LodChain::new(&mesh);
    let black = pbr::Material {
        color: [0., 0., 0., 1.],
        ray_visibility: pbr::RayVisibility::Secondary,
        ..matte()
    };
    let materials = [
        pbr::Material {
            roughness: 1.,
            ray_visibility: pbr::RayVisibility::CameraOnly,
            ..matte()
        },
        pbr::Material {
            metallic: 1.,
            roughness: 0.,
            ..matte()
        },
        pbr::Material {
            emissive: [1.; 3],
            emissive_strength: 1.,
            ..black.clone()
        },
        black,
    ];
    let target = ctx.create_texture(192, 192)?;
    let place = |x: f32, z: f32, r: f32| {
        Mat4::from_translation(Vec3::new(x, 0., z)) * Mat4::from_scale(Vec3::splat(r / 4.))
    };
    // Unfold to a uniform square centered at (2,0,2). The projected
    // solid angle per unit area at the origin is 4 / distance^4.
    let mut expected = 0.;
    for y in 0..32 {
        for x in 0..32 {
            let v = |i: i32| (i as f32 + 0.5) * (0.4 / 32.) - 0.2;
            let d2 = (2. + v(x)).powi(2) + v(y).powi(2) + 4.;
            expected += 4. / (d2 * d2);
        }
    }
    expected *= (0.4_f32 / 32.).powi(2) / std::f32::consts::PI;
    for intersection in modes(&dev) {
        let mut settings = Settings {
            intersection,
            indirect: Cascades {
                levels: 1,
                directions: 4,
                capacity: 8192,
                spacing: 0.2,
            },
            reflections: Some(Reflections {
                screen_steps: 0,
                min_rate: 1.,
                ..Default::default()
            }),
            diffuse: Denoiser::Nrd,
            specular: Denoiser::Nrd,
            ..direct_only()
        };
        settings.filters.nrd.common.split_screen = 1.;
        for (x, z) in [(4., 0.6), (0.6, 0.6), (0.5, 1.5)] {
            let instances = [
                Mat4::IDENTITY,
                Mat4::from_translation(Vec3::new(1., 0., 1.))
                    * Mat4::from_rotation_y(-std::f32::consts::FRAC_PI_2)
                    * Mat4::from_scale(Vec3::splat(0.25)),
                place(0., 2., 0.2) * Mat4::from_rotation_y(std::f32::consts::PI),
                place(0., 0.6, 0.30),
                place(x, z, 0.25),
            ]
            .into_iter()
            .enumerate()
            .map(|(i, model)| pbr::Instance {
                material: i.min(3),
                motion_id: i as u64 + 1,
                geometry: &chain,
                model,
            })
            .collect::<Vec<_>>();
            let scene = pbr::Scene {
                atlas: &atlas,
                materials: &materials,
                instances: &instances,
                msaa: Msaa::Off,
                max_error_pixels: 0.,
                max_transparent_layers: 1,
            };
            let mut renderer = Renderer::new(&ctx);
            renderer
                .render(&scene, &target, View::default(), settings, &[])?
                .wait()?;
            if renderer.report().unwrap().diffuse != Denoiser::Nrd
                || renderer.report().unwrap().specular != Denoiser::Nrd
            {
                assert_ne!(
                    std::env::var("TILEINK_REQUIRE_NRD_CONTROLS").as_deref(),
                    Ok("1")
                );
                return Ok(());
            }
            let pixels = dev.read_f32(renderer.linear().unwrap())?;
            let patch = (90..102)
                .flat_map(|j| &pixels[j * 192 + 90..j * 192 + 102])
                .map(|rgb| rgb[0]);
            let mean = patch.clone().sum::<f32>() / 144.;
            let peak = patch.fold(0., f32::max);
            let clear = x > 1.;
            if clear {
                assert!(
                    (mean - expected).abs() < 0.1 * expected && peak < 2. * expected,
                    "mirror illumination {intersection:?} expected {expected}, mean {mean}, peak {peak}"
                );
            } else {
                assert!(
                    peak < 1e-5,
                    "leak through blocker {x}, {z} in {intersection:?}, peak {peak}"
                );
            }
        }
    }
    ctx.check_validation()?;
    Ok(())
}

fn diffuse_shadow_profile(blocker: Mat4, check: impl Fn(Intersection, &[f32; 192])) -> Result<()> {
    let Some((ctx, dev)) = device()? else {
        return Ok(());
    };
    let (atlas, ready) = pbr::Atlas::upload(&ctx, [])?;
    ready.wait()?;
    let quad = Mesh::with_software_queries(&ctx, &vertices(), QUAD, None)?;
    let panel = LodChain::new(&quad);
    let dark = pbr::Material {
        color: [0., 0., 0., 1.],
        ..matte()
    };
    let materials = [
        matte(),
        dark.clone(),
        pbr::Material {
            emissive: [1.; 3],
            emissive_strength: 80.,
            ..dark
        },
    ];
    let instances = [
        pbr::Instance {
            geometry: &panel,
            motion_id: 1,
            material: 0,
            model: Mat4::IDENTITY,
        },
        pbr::Instance {
            geometry: &panel,
            motion_id: 2,
            material: 1,
            model: blocker,
        },
        pbr::Instance {
            geometry: &panel,
            motion_id: 3,
            material: 2,
            model: Mat4::from_translation(Vec3::new(-3., 0., 4.))
                * Mat4::from_scale(Vec3::splat(0.125)),
        },
    ];
    let scene = pbr::Scene {
        atlas: &atlas,
        materials: &materials,
        instances: &instances,
        msaa: Msaa::Off,
        max_error_pixels: 0.,
        max_transparent_layers: 1,
    };
    let target = ctx.create_texture(192, 112)?;
    let view = View {
        vertical_fov: 0.25,
        ..View::default()
    };
    for intersection in modes(&dev) {
        let mut renderer = Renderer::new(&ctx);
        let mut cfg = Settings {
            intersection,
            indirect: Cascades {
                levels: 1,
                capacity: 1024,
                ..Default::default()
            },
            diffuse: Denoiser::Nrd,
            environment: [0.; 3],
            ..direct_only()
        };
        cfg.filters.nrd.common.frame_time_ms = 16.;
        for _ in 0..30 {
            renderer.render(&scene, &target, view, cfg, &[])?.wait()?;
            if renderer.report().unwrap().diffuse != Denoiser::Nrd {
                assert!(std::env::var_os("TILEINK_REQUIRE_NRD_CONTROLS").is_none());
                return Ok(());
            }
        }
        let px = dev.read_f32(renderer.linear().unwrap())?;
        let profile =
            std::array::from_fn(|x| (24..88).map(|y| px[y * 192 + x][0]).sum::<f32>() / 64.);
        check(intersection, &profile);
    }
    ctx.check_validation()?;
    Ok(())
}

/// An off-camera emitter at z=4 spans x in [-3.5,-2.5]. Its shadow past
/// the right edge of a black card is fully dark to x=0.08*2.5/3.92
/// and fully lit from x=0.08*3.5/3.92. Check reconstruction on a single
/// continuous receiver. There is no screen-space normal or depth edge here.
#[test]
fn hybrid_area_light_keeps_contact_shadow_after_diffuse_filtering() -> Result<()> {
    let blocker = Mat4::from_translation(Vec3::new(-0.125, 0., 0.08))
        * Mat4::from_scale(Vec3::new(0.03125, 0.25, 1.));
    diffuse_shadow_profile(blocker, |intersection, col| {
        let lit = col[116];
        let dark = col[98..102].iter().sum::<f32>() / 4.;
        let penumbra = col[105];
        assert!(
            lit > 0.35 && dark < 0.15 * lit,
            "{intersection:?}: umbra {dark}, open {lit}"
        );
        assert!(
            (0.25 * lit..0.95 * lit).contains(&penumbra),
            "{intersection:?}: umbra {dark}, penumbra {penumbra}, open {lit}"
        );
    })
}
