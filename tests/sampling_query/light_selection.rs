use super::*;
use tileink::scene3d::sampling::{Sampler, Sequence, Sequences};

fn draw() -> Result<LightDraw> {
    Ok(LightDraw {
        sampler: Sampler::new(83, Sequences::uniform(Sequence::OwenSobol), 4)?.frame(17),
        index: 1,
        mask: 255,
    })
}

const fn lamp(kind: LightKind) -> Light {
    Light::new(kind, [1.; 3])
}
const fn at(position: [f32; 3]) -> Light {
    lamp(LightKind::Point { position })
}
fn with_receivers(
    test: impl FnOnce(
        &SamplingDevice,
        &QueryView,
        &mut GpuVisibility,
        GpuLightSampler,
        usize,
    ) -> Result<()>,
) -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let source = layers(&ctx, &chain, &tex, &[0.75])?;
    let mut cache = QueryCache::new(&d);
    let scene = source.queries(&mut cache, |_| QueryFlags::default())?;
    let size = [129, 91];
    let n = (size[0] * size[1]) as usize;
    let mut hits = GpuVisibility::new(&d, size)?;
    hits.run(scene, PrimaryCamera::default())?.wait()?;
    let samples = GpuLightSampler::new(&hits)?;
    test(&d, scene, &mut hits, samples, n)
}

#[test]
fn bvh_follows_receiver_position_and_returns_mixture_weight() -> Result<()> {
    with_receivers(|d, scene, hits, mut samples, n| {
        let lights = GpuLights::new(d, &[at([-0.75, 0., 0.]), at([0.75, 0., 0.])])?;
        samples.run(scene, hits, &lights, draw()?)?.wait()?;
        let image = d.read_f32(samples.output().unwrap())?;
        let mut actual = 0;
        let mut predicted = 0.;
        for i in 0..n {
            let x = (i % 129) as f32;
            let y = (i / 129) as f32;
            let pos = Vec3::new((x + 0.5) * 2. / 129. - 1., 1. - (y + 0.5) * 2. / 91., 0.75);
            let weights = [-0.75, 0.75].map(|x| {
                let d2 = (pos - Vec3::X * x).length_squared();
                0.75 / (d2 * d2.sqrt())
            });
            let p = 0.95 * weights[0] / (weights[0] + weights[1]) + 0.025;
            let left = image[n + i][3] == 1.;
            let expected = if left { p } else { 1. - p };
            assert!((image[2 * n + i][0].recip() - expected).abs() < 2e-5);
            if x < 64. {
                actual += usize::from(left);
                predicted += p;
            }
        }
        assert!((actual as f32 - predicted).abs() < n as f32 * 0.015);
        assert!(actual > n / 3);
        samples.selection = LightSelection::ReGir(LightGrid {
            origin: [3.; 3],
            dimensions: [1; 3],
            ..Default::default()
        });
        samples.run(scene, hits, &lights, draw()?)?.wait()?;
        assert_eq!(image, d.read_f32(samples.output().unwrap())?);
        Ok(())
    })
}

#[test]
fn regir_corrects_repeated_candidates_and_invalidates_on_frame_and_light_changes() -> Result<()> {
    with_receivers(|d, scene, hits, mut samples, n| {
        let grid = LightGrid {
            origin: [-1.; 3],
            dimensions: [1; 3],
            cell_size: 2.,
            slots: 4096,
            candidates: 8,
        };
        samples.selection = LightSelection::ReGir(grid);
        let first = at([0.; 3]);
        let last = Light {
            emission: [3.; 3],
            ..first
        };
        let mut lights = GpuLights::new(d, &[first, last])?;
        let mut run = |lights: &GpuLights, draw: LightDraw| -> Result<_> {
            samples.run(scene, hits, lights, draw)?.wait()?;
            Ok(d.read_f32(samples.output().unwrap())?)
        };
        // A frame whose low bits are all set must still draw all eight
        // candidates. Overlapping frame and index bits degenerates to one.
        let mut params = draw()?;
        params.sampler = params.sampler.frame(1023);
        let image = run(&lights, params)?;
        assert_eq!(image, run(&lights, params)?);
        assert_ne!(
            image,
            run(
                &lights,
                LightDraw {
                    sampler: params.sampler.frame(18),
                    ..params
                }
            )?
        );
        let mut totals = [0.; 2];
        let mut bright = 0;
        for i in 0..n {
            let id = image[n + i][3] as usize - 1;
            bright += id;
            totals[id] += image[2 * n + i][0];
        }
        assert!(bright as f32 / n as f32 > 0.63);
        for total in totals {
            assert!((total / n as f32 - 1.).abs() < 0.09, "{totals:?}");
        }
        lights.update(&[last])?;
        let single = run(&lights, params)?;
        for i in 0..n {
            assert_eq!(single[n + i], [3., 3., 3., 1.]);
            assert!((single[2 * n + i][0] - 1.).abs() < 1e-5);
        }
        lights.update(&[])?;
        assert!(run(&lights, params)?.iter().all(|v| *v == [0.; 4]));
        for bad in [
            LightGrid {
                cell_size: 0.,
                ..grid
            },
            LightGrid {
                origin: [f32::NAN; 3],
                ..grid
            },
            LightGrid {
                dimensions: [1, u32::MAX, 2],
                ..grid
            },
            LightGrid { slots: 0, ..grid },
            LightGrid {
                candidates: 1025,
                ..grid
            },
        ] {
            samples.selection = LightSelection::ReGir(bad);
            assert!(samples.run(scene, hits, &lights, params).is_err());
        }
        Ok(())
    })
}

#[test]
fn bvh_sort_preserves_live_indices_across_pages_and_refits() -> Result<()> {
    with_receivers(|d, scene, hits, mut samples, n| {
        let mut list = vec![at([0.; 3]); 1024];
        list[83].emission = [0.; 3];
        let mut lights = GpuLights::new(d, &list)?;
        samples.run(scene, hits, &lights, draw()?)?.wait()?;
        let image = d.read_f32(samples.output().unwrap())?;
        let mut seen = [false; 1024];
        for i in 0..n {
            let id = image[n + i][3] as usize - 1;
            seen[id] = true;
            assert!((image[2 * n + i][0] - 1023.).abs() < 0.01);
        }
        assert!(!seen[83]);
        assert!(seen[1023]);
        assert!(seen.iter().filter(|v| **v).count() > 1000);
        list.resize(12291, list[0]);
        lights.update(&list)?;
        samples.run(scene, hits, &lights, draw()?)?.wait()?;
        let large = d.read_f32(samples.output().unwrap())?;
        assert!(large[n..2 * n].iter().any(|v| v[3] > 12000.));
        for i in 0..n {
            assert!(
                (large[2 * n + i][0] - 12290.).abs() < 0.08,
                "id {} w {}",
                large[n + i][3],
                large[2 * n + i][0]
            );
        }
        for i in [2049, 12290, 1] {
            list[i].emission = [10000.; 3];
            lights.update(&list)?;
            samples.run(scene, hits, &lights, draw()?)?.wait()?;
            let refit = d.read_f32(samples.output().unwrap())?;
            let fresh = GpuLights::new(d, &list)?;
            samples.run(scene, hits, &fresh, draw()?)?.wait()?;
            let rebuild = d.read_f32(samples.output().unwrap())?;
            assert!(refit == rebuild, "refit page containing {i}");
            assert!(
                refit[n..2 * n]
                    .iter()
                    .filter(|v| v[3] == (i + 1) as f32)
                    .count()
                    > 1500
            );
        }
        list[..1023].fill(Light {
            emission: [0.; 3],
            ..at([0.; 3])
        });
        lights.update(&list[..1024])?;
        samples.run(scene, hits, &lights, draw()?)?.wait()?;
        let image = d.read_f32(samples.output().unwrap())?;
        assert_eq!(image[n][3], 1024.);
        assert_eq!(image[2 * n][0], 1.);
        Ok(())
    })
}

#[test]
fn regir_slots_follow_cell_boundaries_and_preserve_directional_indices() -> Result<()> {
    with_receivers(|d, scene, hits, mut samples, n| {
        let grid = LightGrid {
            origin: [-1., -1., 0.],
            cell_size: 0.5,
            dimensions: [4, 4, 2],
            slots: 256,
            candidates: 16,
        };
        let list = [at([0.75, 0., 0.7]), at([-0.75, 0., 0.7])];
        let mut lights = GpuLights::new(d, &list)?;
        samples.selection = LightSelection::ReGir(grid);
        samples.run(scene, hits, &lights, draw()?)?.wait()?;
        let image = d.read_f32(samples.output().unwrap())?;
        let mut near = [0; 2];
        for i in 0..n {
            let x = i % 129;
            let id = image[n + i][3] as usize;
            if x < 32 && id == 2 {
                near[0] += 1;
            }
            if x >= 97 && id == 1 {
                near[1] += 1;
            }
        }
        assert!(near.iter().all(|&v| v > 32 * 91 * 7 / 10), "{near:?}");
        let sun = lamp(LightKind::Directional {
            direction: [0., 0., 1.],
        });
        lights.update(&[
            sun,
            at([0.; 3]),
            Light {
                emission: [0.; 3],
                ..sun
            },
        ])?;
        for choice in [LightSelection::LightBvh, LightSelection::ReGir(grid)] {
            samples.selection = choice;
            samples.run(scene, hits, &lights, draw()?)?.wait()?;
            let image = d.read_f32(samples.output().unwrap())?;
            let mut totals = [0.; 2];
            for i in 0..n {
                let id = image[n + i][3] as usize - 1;
                assert_eq!(image[i][3] > 1e30, id == 0);
                totals[id] += image[2 * n + i][0];
            }
            for total in totals {
                assert!((total / n as f32 - 1.).abs() < 0.09, "{totals:?}");
            }
        }
        Ok(())
    })
}

#[test]
fn light_di_tracks_counts_cuts_reprojection_and_calibrated_weights() -> Result<()> {
    with_receivers(|d, scene, hits, mut samples, n| {
        let first = at([0.; 3]);
        let mut lights = GpuLights::new(
            d,
            &[
                first,
                Light {
                    emission: [3.; 3],
                    ..first
                },
            ],
        )?;
        let mut draw = draw()?;
        samples.reuse = LightReuse::Restir(RestirLights::default());
        assert!(samples.run(scene, hits, &lights, draw).is_err());
        draw.index = 0;
        samples.reuse = LightReuse::Restir(RestirLights {
            history_limit: 6,
            neighbors: 8,
            budget: CandidateBudget::Fixed(4),
            ..Default::default()
        });
        for (frame, generation, count) in [
            (0, 0, 4.),
            (1, 0, 8.),
            (2, 0, 10.),
            (3, 1, 4.),
            (5, 1, 4.),
            (6, 1, 4.),
            (7, 1, 8.),
        ] {
            if frame == 3 {
                samples.selection = LightSelection::ReGir(LightGrid {
                    slots: 128,
                    dimensions: [2; 3],
                    cell_size: 1.,
                    origin: [-1.; 3],
                    candidates: 8,
                });
            }
            if frame == 6 {
                lights.update(&[first])?;
            }
            hits.run(
                scene,
                PrimaryCamera {
                    generation,
                    ..Default::default()
                },
            )?
            .wait()?;
            draw.sampler = draw.sampler.frame(frame);
            samples.run(scene, hits, &lights, draw)?.wait()?;
            let reservoir = d.read_f32(samples.reservoirs().unwrap())?;
            assert_eq!(reservoir[2 * n + 57][2], count, "frame {frame}");
            let image = d.read_f32(samples.output().unwrap())?;
            let mut totals = [0.; 2];
            for i in 0..n {
                let id = image[n + i][3] as usize - 1;
                totals[id] += image[2 * n + i][0];
                assert_eq!(image[2 * n + i][3], 1.);
            }
            for (id, total) in totals.iter().enumerate() {
                let expected = if id == 1 && frame >= 6 { 0. } else { 1. };
                assert!(
                    (total / n as f32 - expected).abs() < 0.13,
                    "{frame}: {totals:?}"
                );
            }
        }
        samples.reuse = LightReuse::Independent;
        samples.run(scene, hits, &lights, draw)?.wait()?;
        assert!(samples.reservoirs().is_none());
        Ok(())
    })
}

#[test]
fn regir_clipmap_reuses_world_cells_and_drops_obsolete_lamps() -> Result<()> {
    with_receivers(|d, scene, hits, mut samples, n| {
        let first = at([0.; 3]);
        let mut lights = GpuLights::new(
            d,
            &[
                first,
                Light {
                    emission: [3.; 3],
                    ..first
                },
            ],
        )?;
        let clip = LightClipmap {
            cell_size: 0.25,
            dimensions: [5, 5, 5],
            slots: 16,
            levels: 3,
            candidates: 8,
            refresh_period: 4,
        };
        let mut draw = draw()?;
        for frame in 0..5 {
            let x = if frame < 2 { 0. } else { frame as f32 * 0.25 };
            hits.run(
                scene,
                PrimaryCamera {
                    view_projection: Mat4::from_translation(Vec3::X * x),
                    ..Default::default()
                },
            )?
            .wait()?;
            if frame == 4 {
                lights.update(&[first])?;
            }
            draw.sampler = draw.sampler.frame(frame);
            samples.selection = LightSelection::ReGirClipmap(clip);
            samples.run(scene, hits, &lights, draw)?.wait()?;
            let image = d.read_f32(samples.output().unwrap())?;
            assert!(image[2 * n..].iter().all(|v| v[0].is_finite() && v[0] > 0.));
            if frame == 4 {
                assert!(image[n..2 * n].iter().all(|v| v[3] == 1.));
            } else {
                assert!(image[2 * n..].iter().any(|v| (v[0] - 2.).abs() < 1e-4));
            }
        }
        samples.selection = LightSelection::ReGirClipmap(LightClipmap { levels: 0, ..clip });
        assert!(samples.run(scene, hits, &lights, draw).is_err());
        Ok(())
    })
}

#[test]
fn environment_rotation_restarts_reservoirs_only_when_orientation_changes() -> Result<()> {
    with_receivers(|d, scene, hits, mut samples, n| {
        let mut lights = GpuLights::new(d, &[at([0.; 3])])?;
        let sky = GpuEnvironment::from_latlong(d, [2, 1], &[[0.5; 3], [1.; 3]])?;
        let mut draw = draw()?;
        draw.index = 0;
        samples.reuse = LightReuse::Restir(RestirLights {
            history_limit: 8,
            neighbors: 0,
            budget: CandidateBudget::Fixed(4),
            ..Default::default()
        });
        for (frame, q, expected) in [
            (0, [0., 0., 0., 1.], 4.),
            (1, [0., 0., 0., -1.], 8.),
            (2, [0., 1., 0., 0.], 4.),
            (3, [0., 1., 0., 0.], 8.),
        ] {
            lights.set_environment(Some(sky.rotated(q)?))?;
            hits.run(scene, PrimaryCamera::default())?.wait()?;
            draw.sampler = draw.sampler.frame(frame);
            samples.run(scene, hits, &lights, draw)?.wait()?;
            let reservoir = d.read_f32(samples.reservoirs().unwrap())?;
            assert_eq!(reservoir[2 * n + 57][2], expected, "frame {frame}");
        }
        Ok(())
    })
}

#[test]
fn environment_rotation_moves_draws_without_changing_solid_angles() -> Result<()> {
    with_receivers(|d, scene, hits, mut samples, n| {
        let map = GpuEnvironment::from_latlong(
            d,
            [3, 2],
            &[[1000.; 3], [1.; 3], [0.; 3], [0.; 3], [0.1; 3], [0.; 3]],
        )?;
        for invalid in [[0.; 4], [f32::NAN; 4], [f32::INFINITY; 4]] {
            assert!(map.rotated(invalid).is_err());
        }
        let mut lights = GpuLights::new(d, &[])?;
        let mut draw = draw()?;
        draw.mask = 0;
        lights.set_environment(Some(map.clone()))?;
        samples.run(scene, hits, &lights, draw)?.wait()?;
        let original = d.read_f32(samples.output().unwrap())?;
        let q = glam::Quat::from_rotation_x(1.2) * glam::Quat::from_rotation_z(-0.6);
        lights.set_environment(Some(map.rotated((q * 2.).to_array())?))?;
        samples.run(scene, hits, &lights, draw)?.wait()?;
        let rotated = d.read_f32(samples.output().unwrap())?;
        assert_eq!(&original[n..], &rotated[n..]);
        for i in 0..n {
            let expected = q * Vec3::from_slice(&original[i]);
            assert!(expected.distance(Vec3::from_slice(&rotated[i])) < 1e-5);
        }
        Ok(())
    })
}

#[test]
fn light_environment_integrates_solid_angle_and_preserves_hdr_support() -> Result<()> {
    with_receivers(|d, scene, hits, mut samples, n| {
        use std::f32::consts::PI;
        let mut lights = GpuLights::new(d, &[])?;
        let mut pixels = vec![[1.; 3]; 7 * 5];
        assert!(GpuEnvironment::from_latlong(d, [6, 5], &pixels).is_err());
        assert!(GpuEnvironment::from_latlong(d, [1, 1], &[[f32::NAN; 3]]).is_err());
        let mut draw = draw()?;
        draw.mask = 0;
        lights.set_environment(Some(GpuEnvironment::from_latlong(d, [7, 5], &pixels)?))?;
        samples.run(scene, hits, &lights, draw)?.wait()?;
        let image = d.read_f32(samples.output().unwrap())?;
        let mut mean = Vec3::ZERO;
        for i in 0..n {
            let direction = Vec3::from_slice(&image[i]);
            mean += direction;
            assert!((direction.length() - 1.).abs() < 1e-5);
            assert_eq!(image[n + i], [1.; 4]);
            assert!((image[2 * n + i][1] * 4. * PI - 1.).abs() < 2e-5);
        }
        assert!(mean.length() / (n as f32) < 0.03);
        pixels[2] = [120.; 3];
        lights.set_environment(Some(GpuEnvironment::from_latlong(d, [7, 5], &pixels)?))?;
        samples.run(scene, hits, &lights, draw)?.wait()?;
        let image = d.read_f32(samples.output().unwrap())?;
        let mut bright = 0;
        let mut integral = 0.;
        let band = (1. - (PI / 5.).cos()) * 2. * PI / 7.;
        for i in 0..n {
            if image[n + i][0] > 1. {
                bright += 1;
                let dir = Vec3::from_slice(&image[i]);
                assert!(dir.y >= (PI / 5.).cos() - 1e-5);
                let col = dir.z.atan2(dir.x) * 7. / (2. * PI);
                assert!((1.999..3.001).contains(&col));
            }
            integral += image[n + i][0] / image[2 * n + i][1];
        }
        let reference = 4. * PI + band * 119.;
        assert!((integral / n as f32 / reference - 1.).abs() < 0.01);
        assert!((bright as f32 / n as f32 - 120. * band / reference).abs() < 0.04);
        lights.set_environment(Some(GpuEnvironment::from_latlong(d, [1, 1], &[[0.; 3]])?))?;
        samples.run(scene, hits, &lights, draw)?.wait()?;
        assert!(
            d.read_f32(samples.output().unwrap())?
                .iter()
                .all(|v| *v == [0.; 4])
        );
        Ok(())
    })
}
