//! One-factor-at-a-time measurements on a common finite domain.
use super::{Directory, H, KEYS, Result, W, Workload, heap, record, report};
use tileink::{
    NativeContext, NativeSubmission, NativeTexture,
    scene3d::sampling::{SamplingDevice, restir::*},
};

struct Sparse<'a> {
    view: GpuSparse,
    bank: &'a NativeTexture,
    frames: &'a [NativeTexture],
    t: u32,
    offset: u32,
}
impl Workload for Sparse<'_> {
    fn reset(&mut self) {
        self.view.reset();
    }
    fn prepare(&mut self, t: u32, moving: bool) {
        self.t = t;
        self.offset = if moving { t % W } else { W };
    }
    fn run(&mut self) -> Result<NativeSubmission> {
        Ok(self.view.run(Inputs {
            number: self.t,
            generation: 0,
            receivers: &self.frames[self.offset as usize],
            proposals: self.bank,
            draws: 1,
            candidates: 1,
            allocation: None,
        })?)
    }
    fn read(&self) -> Result<Vec<Estimate>> {
        Ok(self.view.read()?)
    }
    fn bytes(&self) -> u64 {
        self.view.texture_bytes()
    }
}

// Plane 4 stores exact integer coordinates and mask. One fifth of the
// primary correspondences are unavailable, with a valid fallback.
fn field(d: &SamplingDevice, t: Option<u32>) -> Result<NativeTexture> {
    let n = (W * H) as usize;
    let mut data = vec![[0.; 4]; 4 * n];
    for i in 0..n {
        let x = i as u32 % W;
        let y = i as u32 / W;
        let offset = t.unwrap_or_default();
        let u = x.wrapping_sub(offset) % W;
        let mv = if t.is_some() { -1. } else { 0. };
        data[i] = [0., 0., 1., 2.];
        data[i + n] = [(u / 32) as f32, 0., 0., 0.];
        data[i + 2 * n] = [
            if (u + y).is_multiple_of(5) {
                W as f32
            } else {
                mv
            },
            0.,
            mv,
            0.,
        ];
        data[i + 3 * n] = [u as f32, y as f32, ((x + offset + y / 2) % W) as f32, 0.];
    }
    Ok(d.upload([W, 4 * H], &data)?)
}

pub(super) fn measure(
    ctx: &NativeContext,
    frames: u32,
    out: &Directory,
    d: &SamplingDevice,
) -> Result<()> {
    use Enhancements as E;
    let mut file = report(out, "ablation.csv")?;
    let entries = (0..KEYS)
        .map(|k| [k as f32, 0., 1. / KEYS as f32, 1.])
        .collect::<Vec<_>>();
    let bank = d.upload([KEYS, 1], &entries)?;
    let inputs = (0..W)
        .map(|t| field(d, Some(t)))
        .chain(std::iter::once_with(|| field(d, None)))
        .collect::<Result<Vec<_>>>()?;
    let full = Settings::new(Strategy::Enhanced);
    let omit = |flag| Settings {
        enhancements: E::ALL.without(flag),
        ..full
    };
    for (label, s) in [
        (
            "Local",
            Settings {
                history_limit: 0,
                spatial_passes: 0,
                ..full
            },
        ),
        ("ReplayPT", Settings::new(Strategy::Path)),
        ("Full", full),
        ("NoPairs", omit(E::PAIRS)),
        ("NoFootprints", omit(E::FOOTPRINTS)),
        ("NoForcedNEE", omit(E::FORCE_NEE)),
        ("NoAlternate", omit(E::ALTERNATE)),
        ("NoRGB", omit(E::MARGINALIZE)),
        (
            "NoSuppression",
            Settings {
                duplication: None,
                ..full
            },
        ),
        (
            "Compact",
            Settings {
                compact_replay: true,
                ..full
            },
        ),
    ] {
        let base = heap(ctx);
        let view = GpuSparse::new(d, [W, H], s, include_str!("ablation.hlsli"))?;
        record(
            ctx,
            &mut file,
            frames,
            label,
            base,
            Sparse {
                view,
                bank: &bank,
                frames: &inputs,
                t: 0,
                offset: 0,
            },
        )?;
    }
    Ok(())
}
