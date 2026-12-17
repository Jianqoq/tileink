//! Real hits, including misses in the denominator, on both native queues.
use super::*;
use tileink::scene3d::{
    Msaa, pbr,
    sampling::{Sampler, Sequence, Sequences},
};

const SIDE: u32 = 65;
const N: usize = 65 * 65;
fn draw(frame: u32) -> Result<LightDraw> {
    Ok(LightDraw {
        sampler: Sampler::new(65, Sequences::uniform(Sequence::Pcg), 8)?.frame(frame),
        index: 0,
        mask: 0,
    })
}
fn lights(d: &SamplingDevice) -> Result<GpuLights> {
    Ok(GpuLights::new(
        d,
        &[Light::new(
            LightKind::Directional {
                direction: [0., 0., 1.],
            },
            [1.; 3],
        )],
    )?)
}
const fn plan(o: EnhancedLights) -> LightReuse {
    LightReuse::Restir(RestirLights {
        strategy: LightStrategy::Enhanced(o),
        budget: CandidateBudget::Fixed(1),
        history_limit: 8,
        neighbors: 0,
    })
}

#[test]
fn light_counts_rejected_pairs_and_ignores_zero_depth_materials() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let scene = layers(&ctx, &chain, &tex, &[0.25])?;
    let mut cache = QueryCache::new(&d);
    let view = scene.queries(&mut cache, |_| QueryFlags::default())?;
    let mut hits = GpuVisibility::new(&d, [SIDE; 2])?;
    let mut lamps = lights(&d)?;
    let mut s = GpuLightSampler::new(&hits)?;
    let mut o = EnhancedLights {
        duplication: None,
        defensive: 0.,
        prefix: PrefixProposal::Hemisphere,
        ..Default::default()
    };
    s.reuse = plan(o);
    for frame in 0..3 {
        hits.run(view, PrimaryCamera::default())?.wait()?;
        s.run(view, &hits, &lamps, draw(frame)?)?.wait()?;
        let data = d.read_f32(s.reservoirs().unwrap())?;
        assert!(
            data[2 * N..3 * N]
                .iter()
                .all(|v| v[2] == (frame + 1) as f32)
        );
    }
    let img = d.read_f32(s.output().unwrap())?;
    let mean = img[2 * N..3 * N].iter().map(|v| v[0]).sum::<f32>() / N as f32;
    assert!((mean - 0.5).abs() < 0.018, "{mean}");
    o.max_bounces = 0;
    o.prefix = PrefixProposal::Surface;
    let sky = GpuEnvironment::from_latlong(&d, [1; 2], &[[1.; 3]])?;
    for frame in 3..5 {
        lamps.set_environment(Some(sky.clone()))?;
        hits.run(view, PrimaryCamera::default())?.wait()?;
        s.reuse = plan(o);
        s.run(view, &hits, &lamps, draw(frame)?)?.wait()?;
        assert_eq!(
            d.read_f32(s.reservoirs().unwrap())?[2 * N][2],
            (frame - 2) as f32
        );
    }
    Ok(())
}

// Looking along +Z sees the exit face of the first slab. Planes on
// either side make the reflection/transmission side observable.
#[test]
fn light_secondary_boundary_sides_and_mapped_vertices() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let (atlas, upload) = pbr::Atlas::upload(&ctx, [([1, 1], &[255, 255, 0, 255][..])])?;
    upload.wait()?;
    for tilted in [false, true] {
        let mesh = Mesh::new(
            &ctx,
            &vertices().map(|mut v| {
                if tilted {
                    v.normal = [0.866_025_4, 0., 0.5];
                }
                v
            }),
            QUAD,
        )?;
        let chain = LodChain::new(&mesh);
        let mut cache = QueryCache::new(&d);
        let mut hits = GpuVisibility::new(&d, [SIDE; 2])?;
        let mut s = GpuLightSampler::new(&hits)?;
        let lamps = lights(&d)?;
        let materials = [pbr::Material {
            roughness: 0.,
            metallic: if tilted { 1. } else { 0. },
            ior: 1.5,
            transmission: if tilted { 0. } else { 1. },
            thickness: 1.,
            ..Default::default()
        }];
        let planes = [0.125, -0.125, 0.375].map(|z| pbr::Instance {
            motion_id: (100. + z * 16.) as u64,
            material: 0,
            geometry: &chain,
            model: Mat4::from_translation(Vec3::Z * z),
        });
        let scene = pbr::Scene {
            instances: &planes,
            materials: &materials,
            atlas: &atlas,
            msaa: Msaa::Off,
            max_error_pixels: 0.,
            max_transparent_layers: 1,
        };
        let view = scene.queries(&mut cache, |_| QueryFlags::default())?;
        hits.set_materials(&atlas, &materials)?;
        let mut inv = Mat4::IDENTITY;
        if !tilted {
            inv.z_axis.x = 1.732_050_8;
        }
        hits.run(
            view,
            PrimaryCamera {
                view_projection: inv.inverse(),
                ..Default::default()
            },
        )?
        .wait()?;
        s.reuse = plan(EnhancedLights {
            min_bounces: 1,
            prefix: PrefixProposal::Surface,
            ..Default::default()
        });
        s.run(view, &hits, &lamps, draw(0)?)?.wait()?;
        let data = d.read_f32(s.output().unwrap())?;
        if tilted {
            assert!(data.iter().all(|v| *v == [0.; 4]));
        } else {
            assert!(
                data[3 * N..4 * N]
                    .iter()
                    .all(|v| (v[2] + 0.125).abs() < 1e-4)
            );
        }
    }
    Ok(())
}

const fn tile(i: usize, plane: usize) -> usize {
    (plane / 3) * 3 * N + ((i / SIDE as usize) * 3 + plane % 3) * SIDE as usize + i % SIDE as usize
}

#[test]
fn light_secondary_compacts_nested_boundaries_and_tracks_probability() -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    // Yellow/green checker in the red channel. At the second vertex the
    // cone covers several texels, so the sRGB mip must be linear gray.
    let checker: Vec<_> = (0..64)
        .flat_map(|i| [if (i / 8 + i % 8) % 2 == 0 { 255 } else { 0 }, 255, 0, 255])
        .collect();
    let (atlas, job) = pbr::Atlas::upload(&ctx, [([8, 8], checker.as_slice())])?;
    job.wait()?;
    let plane = vertices().map(|mut v| {
        v.uv = [v.position[0] * 32., v.position[1] * 32.];
        v
    });
    let mut v = plane.to_vec();
    v.extend(plane.map(|mut v| {
        v.position[2] = 1.;
        v
    }));
    let mesh = Mesh::new(&ctx, &v, &[0, 2, 1, 2, 0, 3, 4, 5, 6, 6, 7, 4])?;
    let slab = LodChain::new(&mesh);
    let mut cache = QueryCache::new(&d);
    let mut materials = [1.5, 1.333].map(|ior| pbr::Material {
        ior,
        transmission: 1.,
        roughness: 0.,
        metallic: 0.,
        thickness: 1.,
        ..Default::default()
    });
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
        geometry: &slab,
        material: j,
        motion_id: 1 + j as u64,
        model: Mat4::from_translation(Vec3::Z * (0.125 + 0.25 * j as f32))
            * Mat4::from_scale(Vec3::new(1., 1., 0.75 - 0.5 * j as f32)),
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
    let mut hits = GpuVisibility::new(&d, [SIDE; 2])?;
    hits.request_materials(&atlas, &materials, MaterialOutput::Core, None)?;
    hits.run(view, PrimaryCamera::default())?.wait()?;
    let mut paths = GpuPathSampler::new(&hits)?;
    let lamps = lights(&d)?;
    assert!(paths.output().is_none());
    let mut mass = 1.;
    for (i, (incident, outgoing, depth)) in [
        (1_f32, 1.5, 0.),
        (1.5, 1.333, 1.),
        (1.333, 1.5, 2.),
        (1.5, 1., 1.),
    ]
    .into_iter()
    .enumerate()
    {
        let budget = PathBudget {
            max_bounces: i as u32,
            ..Default::default()
        };
        paths.run(view, &hits, &lamps, draw(0)?, budget)?.wait()?;
        let img = d.read_f32(paths.output().unwrap())?;
        assert!(img.iter().flatten().all(|v| v.is_finite()));
        let mut through = 0;
        let fresnel = ((incident - outgoing) / (incident + outgoing)).powi(2);
        for p in 0..N {
            let at = |j| img[tile(p, j)];
            if (at(0)[2] - (0.125 + 0.25 * i as f32)).abs() > 0.0001 {
                continue;
            }
            let boundary = at(4);
            assert_eq!(&boundary[0..3], &[incident, outgoing, depth]);
            if i == 1 {
                assert!((at(10)[0] - 0.5).abs() < 0.012, "filtered {:?}", at(10));
                assert_eq!(&at(10)[1..], &[1., 0., 0.]);
                assert!((at(3)[2] - 2. / SIDE as f32).abs() < 1e-5);
                assert!((at(3)[0] - at(0)[0] * 32.).abs() < 0.001);
            }
            let event = at(1);
            if boundary[3] == 1. {
                assert!(event[2] > 0.999);
                assert!((event[3] - (1. - fresnel)).abs() < 1e-5);
                through += 1;
            } else {
                assert!((event[3] - fresnel).abs() < 1e-5);
            }
            assert_eq!(at(5)[3] as u32, (1 << (i + 1)) - 1);
            assert_eq!(at(7), [1., 0., 1., 1.]);
        }
        mass *= 1. - fresnel;
        assert!(
            (through as f32 / N as f32 - mass).abs() < 0.02,
            "depth {i} count {through} expected {mass}"
        );
    }
    let budget = PathBudget {
        max_bounces: 1,
        roulette: Some(Roulette {
            start: 0,
            survival: 0.5,
        }),
        ..Default::default()
    };
    paths.run(view, &hits, &lamps, draw(1)?, budget)?.wait()?;
    let img = d.read_f32(paths.output().unwrap())?;
    let mut kept = 0;
    for p in 0..N {
        let at = |j| img[tile(p, j)];
        if at(2)[3] == 1. {
            assert!((at(5)[0].exp2() - 0.48).abs() < 1e-5);
            assert_eq!(at(5)[1], 0.5);
            kept += 1;
        }
    }
    assert!((kept as f32 / N as f32 - 0.48).abs() < 0.025);
    // A class can become empty on any bounce. Sequence routing and
    // indirect order must not affect determinism for a fixed address.
    let mixed = LightDraw {
        sampler: Sampler::new(
            23,
            Sequences::uniform(Sequence::OwenSobol)
                .with(
                    tileink::scene3d::sampling::Domain::ScatterChoice,
                    Sequence::Stbn,
                )
                .with(
                    tileink::scene3d::sampling::Domain::Termination,
                    Sequence::ZPlusPlus,
                ),
            8,
        )?,
        ..draw(0)?
    };
    let deep = PathBudget {
        max_bounces: 7,
        ..PathBudget::default()
    };
    paths.run(view, &hits, &lamps, mixed, deep)?.wait()?;
    let first = d.read_f32(paths.output().unwrap())?;
    assert!(first.iter().flatten().all(|v| v.is_finite()));
    let mut visited = Vec::new();
    paths
        .run_with_vertices(view, &hits, &lamps, mixed, deep, |depth, _, _| {
            visited.push(depth);
            Ok(())
        })?
        .wait()?;
    assert_eq!(visited, (0..=7).collect::<Vec<_>>());
    assert_eq!(first, d.read_f32(paths.output().unwrap())?);
    for bad in [
        PathBudget {
            max_bounces: 8,
            ..budget
        },
        PathBudget {
            exterior_ior: f32::NAN,
            ..budget
        },
        PathBudget {
            roulette: Some(Roulette {
                start: 0,
                survival: 0.,
            }),
            ..budget
        },
    ] {
        assert!(paths.run(view, &hits, &lamps, draw(0)?, bad).is_err());
    }
    Ok(())
}
