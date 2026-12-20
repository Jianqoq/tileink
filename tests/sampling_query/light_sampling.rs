//! Independent light draws may share their output within a batch.
use super::*;
use tileink::scene3d::sampling::{Sampler, Sequence, Sequences};
const SIZE: [u32; 2] = [129, 97];
const N: usize = 129 * 97;
fn fixture(
    f: impl FnOnce(
        &NativeContext,
        &SamplingDevice,
        &QueryView,
        &GpuLights,
        &mut GpuVisibility,
        LightDraw,
    ) -> Result<()>,
    closed: bool,
) -> Result<()> {
    let Some((ctx, d)) = device()? else {
        return Ok(());
    };
    let mesh = Mesh::new(&ctx, &vertices(), QUAD)?;
    let chain = LodChain::new(&mesh);
    let tex = ctx.create_texture(1, 1)?;
    let scene = if closed {
        enclosure(&ctx, &chain, &tex)?
    } else {
        layers(&ctx, &chain, &tex, &[0.125, -0.125, 0.375])?
    };
    let mut cache = QueryCache::new(&d);
    let view = scene.queries(&mut cache, |_| QueryFlags::default())?;
    let mut hits = GpuVisibility::new(&d, SIZE)?;
    let lights = GpuLights::new(
        &d,
        &[Light::new(
            LightKind::Directional {
                direction: [1., 0., 0.],
            },
            [1.; 3],
        )],
    )?;
    let draw = LightDraw {
        sampler: Sampler::new(609, Sequences::uniform(Sequence::Pcg), 16)?,
        index: 0,
        mask: 0,
    };
    f(&ctx, &d, view, &lights, &mut hits, draw)
}
fn camera() -> PrimaryCamera {
    PrimaryCamera {
        view_projection: Mat4::from_scale(Vec3::new(1.25, 1.25, 0.75)),
        ..Default::default()
    }
}
#[test]
fn light_sampling_shared_requests_avoid_duplicate_draws() -> Result<()> {
    fixture(
        |_, d, view, lights, hits, draw| {
            let a = LightRequest {
                selection: LightSelection::LightBvh,
                index: 0,
                mask: 0,
            };
            let mut plan = GpuLightBatch::new(hits, &[a, a, LightRequest { mask: 255, ..a }])?;
            assert_eq!(plan.unique(), 2);
            assert!(plan.output(0).is_none());
            for frame in 0..2 {
                hits.run(view, camera())?.wait()?;
                for job in plan.run(view, hits, lights, draw.sampler.frame(frame))? {
                    job.wait()?;
                }
                assert!(std::ptr::eq(
                    plan.output(0).unwrap(),
                    plan.output(1).unwrap()
                ));
                assert!(!std::ptr::eq(
                    plan.output(0).unwrap(),
                    plan.output(2).unwrap()
                ));
                let values = d.read_f32(plan.output(1).unwrap())?;
                assert_eq!(values.len(), 3 * N);
                assert!(values.iter().flatten().all(|v| v.is_finite()));
            }
            Ok(())
        },
        true,
    )
}
