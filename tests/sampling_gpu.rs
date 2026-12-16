#[path = "support/graphics.rs"]
mod graphics;
use tileink::scene3d::sampling::*;

#[test]
fn addressed_samples_match_cpu() -> Result<(), Box<dyn std::error::Error>> {
    let ctx = graphics::context()?;
    let d = SamplingDevice::new(&ctx);
    assert_eq!(d.table_bytes(), 0);
    for seq in Sequence::ALL {
        let g = SampleGrid::new(&d, [17, 11], seq)?;
        let base = Sampler::new(91, Sequences::uniform(seq), 64)?;
        let a = Address::new([137, 255], Domain::LightSurface).at(1, 3);
        assert!(g.run(base, a, Probe::Pair(64)).is_err());
        for (frame, probe) in [
            (129, Probe::Pair(4)),
            (u32::MAX, Probe::Triple(63)),
            (
                7,
                Probe::Integrate {
                    count: 16,
                    offset: 3,
                },
            ),
        ] {
            let s = base.frame(frame);
            g.run(s, a, probe)?.wait()?;
            let pixels = g.read()?;
            assert_eq!(pixels.len(), 17 * 11);
            for (j, p) in pixels.into_iter().enumerate() {
                let pos = [j as u32 % 17, j as u32 / 17];
                let addr = Address {
                    pixel: [pos[0] + 137, pos[1] + 255],
                    ..a
                };
                let what = (seq, frame, pos);
                match probe {
                    Probe::Pair(i) => assert_eq!(p[..2], s.sample_2d(addr, i).unwrap(), "{what:?}"),
                    Probe::Triple(i) => {
                        assert_eq!(p[..3], s.sample_3d(addr, i).unwrap(), "{what:?}");
                    }
                    Probe::Integrate { count, offset } => {
                        let value = (0..count)
                            .map(|i| {
                                diagnostics::signal(pos, offset, s.sample_2d(addr, i).unwrap())
                            })
                            .sum::<f32>()
                            / count as f32;
                        assert!((p[0] - value).abs() < 0.00001, "{what:?} {value} {p:?}");
                    }
                }
            }
        }
    }
    assert_eq!(d.table_bytes(), 131_072);
    adaptive(&d)?;
    let routes = Sequences::default()
        .with(Domain::Camera, Sequence::ZPlusPlus)
        .with(Domain::User, Sequence::Stbn)
        .with(Domain::Reservoir, Sequence::Pcg);
    let multi = SampleGrid::routed(&d, [1, 1], routes)?;
    for domain in [
        Domain::Camera,
        Domain::User,
        Domain::Time,
        Domain::Reservoir,
    ] {
        let addr = Address::new([910, 51], domain);
        let s = Sampler::new(46, routes, 13)?.frame(771);
        multi.run(s, addr, Probe::Triple(7))?.wait()?;
        assert_eq!(multi.read()?[0][..3], s.sample_3d(addr, 7).unwrap());
    }
    ctx.check_validation()?;
    Ok(())
}

fn adaptive(d: &SamplingDevice) -> Result<(), Box<dyn std::error::Error>> {
    let limits = Adaptive::default();
    let mut counts = GpuBudget::new(d, [19, 11])?;
    assert!(counts.read().is_err());
    let mut g = SampleGrid::new(d, [19, 11], Sequence::Stbn)?;
    let a = Address::new([0, 0], Domain::User);
    let plan = SamplingPlan::new(
        3,
        Sequences::uniform(Sequence::Stbn),
        Allocation::Adaptive(limits),
    )?;
    let _pilot = g.run(
        plan.frame(1),
        a,
        Probe::Integrate {
            count: 8,
            offset: 0,
        },
    )?;
    let _job = counts.allocate(limits, g.texture())?;
    g.run_allocated(plan.frame(2), a, 0, &counts)?.wait()?;
    let output = g.read()?;
    let data = counts.read()?;
    for y in [0, 8] {
        for x in [0, 8, 16] {
            let lane = |j: usize| {
                let (u, v) = (x + j % 8, y + j / 8);
                (u < 19 && v < 11).then_some(u + 19 * v)
            };
            let scores =
                std::array::from_fn(|j| lane(j).map_or(0., |k| limits.priority(data[k][2], 0.)));
            let expected = budget::allocate_tile(limits, &scores)?;
            for (j, n) in expected.into_iter().enumerate() {
                if let Some(i) = lane(j) {
                    assert_eq!(output[i][2], data[i][0]);
                    assert_eq!(data[i][0], n as f32, "tile {x} {y} lane {j}");
                }
            }
        }
    }
    let mut next = GpuBudget::new(d, [19, 11])?;
    next.reproject(limits, g.texture(), &counts, Motion::Translation([-1., 0.]))?
        .wait()?;
    let reprojected = next.read()?;
    for (i, c) in reprojected.iter().enumerate() {
        if i % 19 == 0 {
            assert_eq!(c[3], -1.);
            continue;
        }
        let d = output[i - 1][0] - data[i - 1][1];
        assert!((c[1] - (data[i - 1][1] + 0.25 * d)).abs() < 1e-5);
        assert!((c[3] - d.abs()).abs() < 1e-5);
    }
    // W=0 in a raw measurement, so a field sourced from it rejects every donor.
    next.reproject(limits, g.texture(), &counts, Motion::Field(g.texture()))?
        .wait()?;
    assert!(next.read()?.iter().all(|p| p[3] == -1. && p[0] == 4.));
    Ok(())
}
