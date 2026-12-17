//! Linear-space contracts shared by the sampling and integration stages.
use super::*;
use tileink::scene3d::{
    Msaa, pbr,
    sampling::{Sampler, Sequence, Sequences},
};

fn sampler() -> Result<Sampler> {
    Ok(Sampler::new(
        42,
        Sequences::uniform(Sequence::OwenSobol),
        12,
    )?)
}

// Orthographic pixels are 64 times taller than they are wide. A scalar
// footprint from the tall axis erases the horizontal signal in the mirror.
#[test]
fn mirror_preserves_independent_pixel_axes() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let stripes: Vec<_> = (0..8)
        .flat_map(|i| [if i % 2 == 0 { 0 } else { 255 }, 0, 0, 255])
        .collect();
    let (atlas, job) = pbr::Atlas::upload(&ctx, [([8, 1], stripes.as_slice())])?;
    job.wait()?;
    let v = vertices().map(|mut v| {
        v.uv = [v.position[0] * 0.5 + 0.5, 0.5];
        v
    });
    let mesh = Mesh::new(&ctx, &v, QUAD)?;
    let chain = LodChain::new(&mesh);
    let mut materials = [
        pbr::Material {
            metallic: 1.,
            roughness: 0.,
            ..Default::default()
        },
        pbr::Material::default(),
    ];
    materials[1].maps[0] = Some(pbr::Map {
        image: 0,
        uv: 0,
        address: [tileink::scene3d::AddressMode::Repeat; 2],
        nearest: true,
        minification: pbr::Minification::default(),
        offset: [0.; 2],
        scale: [1.; 2],
        rotation: 0.,
    });
    let instances = [0, 1].map(|j| pbr::Instance {
        motion_id: 1 + j as u64,
        geometry: &chain,
        material: j,
        model: Mat4::from_translation(Vec3::Z * [0.125, -0.125][j]),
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
    let mut hits = GpuVisibility::new(&d, [64, 1])?;
    hits.set_materials(&atlas, &materials)?;
    hits.run(view, PrimaryCamera::default())?.wait()?;
    let lamps = GpuLights::new(&d, &[])?;
    let mut paths = GpuPathSampler::new(&hits)?;
    paths
        .run(
            view,
            &hits,
            &lamps,
            LightDraw {
                sampler: sampler()?,
                index: 0,
                mask: 255,
            },
            PathBudget {
                max_bounces: 1,
                ..Default::default()
            },
        )?
        .wait()?;
    let pixels = d.read_f32(paths.output().unwrap())?;
    for x in 0..64 {
        assert!((pixels[x][2] + 0.125).abs() < 1e-5);
        assert_eq!(
            pixels[640 + x][0],
            if (x / 8) % 2 == 0 { 0. } else { 1. },
            "x={x}"
        );
    }
    Ok(())
}

// Two independent decisions must not reuse the same 2-D digital net:
// selecting between panels and sampling their surfaces couples dimensions.
#[test]
fn reference_many_light_error_contracts_with_more_draws() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let (atlas, job) = pbr::Atlas::upload(&ctx, [])?;
    job.wait()?;
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let scene = layers(&ctx, &chain, &tex, &[0.5])?;
    let mut cache = QueryCache::new(&d);
    let view = scene.queries(&mut cache, |_| QueryFlags::default())?;
    let mut hits = GpuVisibility::new(&d, [32, 32])?;
    hits.set_materials(
        &atlas,
        &[pbr::Material {
            metallic: 0.,
            specular: 0.,
            ..Default::default()
        }],
    )?;
    hits.run(view, PrimaryCamera::default())?.wait()?;
    let mut pt = GpuReferenceTracer::new(&hits)?;
    let lights = [-0.5, 0.5].map(|x| {
        Light::new(
            LightKind::Rectangle {
                center: [x, 0., -0.5],
                edge_u: [1., 0., 0.],
                edge_v: [0., 1., 0.],
            },
            [1.; 3],
        )
    });
    let lamps = GpuLights::new(&d, &lights)?;
    // Independent area quadrature for the two adjacent unit panels.
    let mut truth = Vec::new();
    for i in 0..1024 {
        let x = (f64::from(i % 32) + 0.5) / 16. - 1.;
        let y = (f64::from(i / 32) + 0.5) / 16. - 1.;
        let mut sum = 0.;
        for j in 0..2048 {
            let u = (f64::from(j % 64) + 0.5) / 32. - 1.;
            let v = (f64::from(j / 64) + 0.5) / 32. - 0.5;
            sum += 1. / (1. + (x - u).powi(2) + (y - v).powi(2)).powi(2);
        }
        truth.push(sum / (1024. * std::f64::consts::PI));
    }
    let mut first = 0.;
    for samples in [8, 256] {
        pt.render(
            view,
            &hits,
            &lamps,
            ReferenceSettings {
                samples,
                max_bounces: 0,
                ..Default::default()
            },
        )?
        .wait()?;
        let img = d.read_f32(pt.output().unwrap())?;
        let rmse = (img
            .iter()
            .zip(&truth)
            .map(|(v, r)| (f64::from(v[0]) - r).powi(2))
            .sum::<f64>()
            / 1024.)
            .sqrt();
        if samples == 8 {
            first = rmse;
        } else {
            assert!(rmse < first * 0.45 && rmse < 0.015, "{first} -> {rmse}");
        }
    }
    Ok(())
}

// The two halves have independent UV corners as in a split-normal export.
// A ray starting on their common edge must not enter the same slab twice.
#[test]
fn glass_seams_survive_deindexed_grazing_paths() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let (atlas, job) = pbr::Atlas::upload(&ctx, [])?;
    job.wait()?;
    let mut vertices = Vec::new();
    for i in 0..128 {
        let edge = |k: u32, z: f32| {
            let a = std::f32::consts::TAU * (k % 128) as f32 / 128.;
            Vertex {
                position: [0.48 * a.cos(), z, 0.6 + 0.48 * a.sin()],
                normal: [a.cos(), 0., a.sin()],
                uv: [0.; 2],
            }
        };
        let [a, b, c, e] = [edge(i, -2.), edge(i + 1, -2.), edge(i + 1, 2.), edge(i, 2.)];
        vertices.extend([a, c, b, a, e, c]);
    }
    let mesh = Mesh::new(
        &ctx,
        &vertices,
        &(0..vertices.len() as u32).collect::<Vec<_>>(),
    )?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let scene = layers(&ctx, &chain, &tex, &[0.])?;
    let mut cache = QueryCache::new(&d);
    let view = scene.queries(&mut cache, |_| QueryFlags::default())?;
    let mut hits = GpuVisibility::new(&d, [128, 8])?;
    let material = pbr::Material {
        transmission: 1.,
        roughness: 0.,
        metallic: 0.,
        thickness: 1.,
        ..Default::default()
    };
    hits.set_materials(&atlas, &[material])?;
    hits.run(view, PrimaryCamera::default())?.wait()?;
    let mut pt = GpuReferenceTracer::new(&hits)?;
    let lamps = GpuLights::new(&d, &[])?;
    pt.render(
        view,
        &hits,
        &lamps,
        ReferenceSettings {
            samples: 80,
            ..Default::default()
        },
    )?
    .wait()?;
    assert!(
        d.read_f32(pt.output().unwrap())?
            .iter()
            .all(|p| *p == [0., 0., 0., 1.])
    );
    Ok(())
}

// Integrate the normal-incidence reflection kernel over the exit
// hemisphere in f64. This uses neither the GPU proposal nor its PDF.
fn layered_furnace() -> f32 {
    let ggx = |r: f64| {
        let a2 = r.powi(4);
        (0..16384)
            .map(|i| {
                let z = (f64::from(i) + 0.5) / 16384.;
                let denom = 1. + (a2 - 1.) * (1. + z) * 0.5;
                let smith = 2. * z / (z + (a2 * (1. - z * z) + z * z).sqrt());
                a2 * smith / (2. * denom * denom)
            })
            .sum::<f64>()
            / 16384.
    };
    // Coat Fresnel = 4%. White sheen takes half the remaining budget.
    // Charlie exponent 4 integrates to 1/8 over the upper hemisphere.
    (0.04 * ggx(0.4) + 0.48 * (0.125 + 0.7 * 0.96 + (0.3 + 0.7 * 0.04) * ggx(0.32))) as f32
}

#[test]
fn reference_lambert_furnace_mirror_and_energy_bound() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let (atlas, upload) = pbr::Atlas::upload(&ctx, [])?;
    upload.wait()?;
    let mesh = Mesh::new(&ctx, &vertices(), &[0, 2, 1, 2, 0, 3])?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let scene = layers(&ctx, &chain, &tex, &[0.5])?;
    let mut cache = QueryCache::new(&d);
    let view = scene.queries(&mut cache, |_| QueryFlags::default())?;
    let mut hits = GpuVisibility::new(&d, [17, 13])?;
    let mut pt = GpuReferenceTracer::new(&hits)?;
    let mut lamps = GpuLights::new(
        &d,
        &[Light::new(
            LightKind::Directional {
                direction: [0., 0., 1.],
            },
            [std::f32::consts::PI; 3],
        )],
    )?;
    let lambert = pbr::Material {
        color: [0.25, 0.5, 0.75, 1.],
        metallic: 0.,
        specular: 0.,
        ..Default::default()
    };
    let opts = ReferenceSettings {
        samples: 16,
        max_bounces: 1,
        ..Default::default()
    };
    assert!(pt.output().is_none());
    for case in 0..5 {
        let mat = match case {
            0 | 1 => lambert.clone(),
            2 => pbr::Material {
                roughness: 0.,
                ..Default::default()
            },
            3 => pbr::Material {
                roughness: 1.,
                ..Default::default()
            },
            _ => pbr::Material {
                roughness: 0.32,
                metallic: 0.3,
                sheen: [1.; 3],
                sheen_roughness: 0.5,
                clearcoat: 1.,
                coat_roughness: 0.4,
                ..Default::default()
            },
        };
        if case == 1 {
            lamps = GpuLights::new(&d, &[])?;
            lamps.set_environment(Some(GpuEnvironment::from_latlong(&d, [1, 1], &[[1.; 3]])?))?;
        }
        hits.set_materials(&atlas, &[mat])?;
        hits.run(view, PrimaryCamera::default())?.wait()?;
        pt.render(view, &hits, &lamps, opts)?.wait()?;
        let img = d.read_f32(pt.output().unwrap())?;
        assert!(
            img.iter()
                .all(|v| v[3] == 1. && v.iter().all(|x| x.is_finite() && *x >= 0.))
        );
        for j in 0..3 {
            let mean = img.iter().map(|v| v[j]).sum::<f32>() / img.len() as f32;
            let expected = match case {
                0 | 1 => lambert.color[j],
                // Multiple scattering returns the single-scatter loss ln(2).
                2 | 3 => 1.,
                _ => layered_furnace(),
            };
            assert!(
                (mean - expected).abs()
                    < if case == 0 || case == 2 {
                        0.0001
                    } else {
                        0.035
                    },
                "case={case} measured={mean} expected={expected}"
            );
            assert!(mean > 0. && mean < 1.035);
        }
    }
    for bad in [
        ReferenceSettings { samples: 0, ..opts },
        ReferenceSettings {
            max_bounces: 33,
            ..opts
        },
    ] {
        assert!(pt.render(view, &hits, &lamps, bad).is_err());
    }
    Ok(())
}

#[test]
fn indirect_light_reaches_the_camera_only_after_a_mirror_bounce() -> Result<()> {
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
    // Mixed-length reservoirs are stochastic even with one point light.
    // Use enough independent pixels to test their expectation.
    let mut hits = GpuVisibility::new(&d, [96, 96])?;
    hits.set_materials(&atlas, &materials)?;
    hits.run(
        view,
        PrimaryCamera {
            view_projection: Mat4::from_scale(Vec3::new(1000., 1000., 1.)),
            ..Default::default()
        },
    )?
    .wait()?;
    // The diffuse surface behind the camera receives pi irradiance at
    // its centre. The light has zero area and cannot illuminate a delta
    // mirror by a continuous connection.
    let lamps = GpuLights::new(
        &d,
        &[Light::new(
            LightKind::Point { position: [0.; 3] },
            [std::f32::consts::PI * 0.25; 3],
        )],
    )?;
    let mut pt = GpuReferenceTracer::new(&hits)?;
    for depth in [0, 1] {
        pt.render(
            view,
            &hits,
            &lamps,
            ReferenceSettings {
                samples: 5,
                max_bounces: depth,
                ..Default::default()
            },
        )?
        .wait()?;
        for pixel in d.read_f32(pt.output().unwrap())? {
            assert_eq!(pixel[3], 1.);
            for j in 0..3 {
                let expected = if depth == 0 {
                    0.
                } else {
                    materials[1].color[j]
                };
                assert!(
                    (pixel[j] - expected).abs() < 0.0001,
                    "depth={depth} {pixel:?}"
                );
            }
        }
    }
    let mut transport = GpuTransport::new(&hits)?;
    for reuse in [
        TransportReuse::Off,
        TransportReuse::Direct,
        TransportReuse::Indirect,
        TransportReuse::Path,
        TransportReuse::Enhanced,
    ] {
        let mut settings = TransportSettings {
            mode: TransportMode::Hybrid,
            reuse,
            ..Default::default()
        };
        settings.rays.max_bounces = 1;
        transport.render(view, &hits, &lamps, settings)?.wait()?;
        let guides = transport
            .signals(&hits)
            .ok_or("missing current primary guides")?;
        assert_eq!(guides.visibility.size(), hits.hits().size());
        assert_eq!(guides.radiance.size(), (96, 96));
        let pixels = d.read_f32(transport.output().unwrap())?;
        let avg = pixels.iter().map(|p| p[2]).sum::<f32>() / pixels.len() as f32;
        let tolerance = if reuse == TransportReuse::Enhanced {
            0.035
        } else {
            0.001
        };
        assert!((avg - 0.75).abs() < tolerance, "{reuse:?} {avg}");
        if reuse == TransportReuse::Off {
            transport
                .render_raster(view, &hits, &lamps, hits.hits(), settings)?
                .wait()?;
            assert_eq!(pixels, d.read_f32(transport.output().unwrap())?);
            assert!(transport.signals(&hits).is_none());
        }
        if reuse != TransportReuse::Off {
            settings.mode = TransportMode::Reference;
            assert!(transport.render(view, &hits, &lamps, settings).is_err());
        }
    }
    hits.run(view, PrimaryCamera::default())?.wait()?;
    assert!(transport.signals(&hits).is_none());
    Ok(())
}

#[test]
fn contribution_ownership_is_unique_and_complete() -> Result<()> {
    let direct = LightReuse::Restir(RestirLights::default());
    let range = |min, max| {
        LightReuse::Restir(RestirLights {
            strategy: LightStrategy::Enhanced(EnhancedLights {
                min_bounces: min,
                max_bounces: max,
                ..Default::default()
            }),
            ..Default::default()
        })
    };
    let p = ContributionPlan::new(4, &[range(2, 4), direct, range(1, 1)])?;
    assert_eq!(
        (0..6).map(|i| p.owner(i)).collect::<Vec<_>>(),
        [Some(1), Some(2), Some(0), Some(0), Some(0), None]
    );
    assert!(ContributionPlan::new(1, &[direct, range(0, 1)]).is_err());
    assert!(ContributionPlan::new(2, &[direct, range(2, 2)]).is_err());
    assert!(ContributionPlan::new(0, &[direct, direct]).is_err());
    assert!(ContributionPlan::new(8, &[range(0, 8)]).is_err());
    Ok(())
}

#[test]
fn overlapping_volumes_preserve_the_last_entered_medium() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let (atlas, job) = pbr::Atlas::upload(&ctx, [])?;
    job.wait()?;
    let mut v = vertices().to_vec();
    v.extend(vertices().map(|mut v| {
        v.position[2] = 1.;
        v
    }));
    let mesh = Mesh::new(&ctx, &v, &[0, 2, 1, 2, 0, 3, 4, 5, 6, 6, 7, 4])?;
    let chain = LodChain::new(&mesh);
    let materials = [1.5, 1.33].map(|ior| pbr::Material {
        ior,
        transmission: 1.,
        roughness: 0.,
        metallic: 0.,
        thickness: 1.,
        ..Default::default()
    });
    let mut hits = GpuVisibility::new(&d, [32, 1])?;
    let mut paths = GpuPathSampler::new(&hits)?;
    let lights = GpuLights::new(&d, &[])?;
    hits.set_materials(&atlas, &materials)?;
    for (inside, z, depth, expected) in [
        (false, [0.1, 0.3], 2, [1.33, 1.33, 2.]),
        (false, [0.1, 0.3], 3, [1.33, 1., 1.]),
        (true, [-0.4, -0.2], 0, [1.33, 1.33, 2.]),
        (true, [-0.4, -0.2], 1, [1.33, 1., 1.]),
    ] {
        let planes = [0, 1].map(|j| pbr::Instance {
            motion_id: j as u64 + 1,
            geometry: &chain,
            material: j,
            model: Mat4::from_translation(Vec3::Z * z[j])
                * Mat4::from_scale(Vec3::new(1., 1., 0.5)),
        });
        let scene = pbr::Scene {
            instances: &planes,
            materials: &materials,
            atlas: &atlas,
            msaa: Msaa::Off,
            max_error_pixels: 0.,
            max_transparent_layers: 1,
        };
        let mut cache = QueryCache::new(&d);
        let view = scene.queries(&mut cache, |_| QueryFlags::default())?;
        hits.run(view, PrimaryCamera::default())?.wait()?;
        let draw = LightDraw {
            sampler: sampler()?,
            index: 0,
            mask: 255,
        };
        paths
            .run(
                view,
                &hits,
                &lights,
                draw,
                PathBudget {
                    max_bounces: depth,
                    ..Default::default()
                },
            )?
            .wait()?;
        let img = d.read_f32(paths.output().unwrap())?;
        let count = img[128..160].iter().filter(|v| v[..3] == expected).count();
        assert!(
            count >= 24,
            "inside={inside}, depth={depth} got {:?} ({count})",
            img[128]
        );
    }
    Ok(())
}
