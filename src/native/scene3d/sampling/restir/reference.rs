use super::super::{Address, Domain, Sampler, Sequence, Sequences, reuse::reproject};
use super::{
    Enhancements, Frame, Path, Pixel, Proposal, Request, Result, Settings,
    catalog::{Local, Lookup},
    config::Stamp,
    gris::{Sample, Stream, share},
    pairs::Patterns,
};

/// Selected sample for future reuse and the current RGB estimator. Enhanced
/// marginalizes color, so RGB cannot be used to reconstruct the reservoir.
#[derive(Debug, Default, Clone, Copy)]
pub struct Estimate {
    pub key: Option<u32>,
    pub confidence: f32,
    pub weight: f32,
    pub origin: u32,
    pub age: u32,
    pub rgb: [f32; 3],
    pub duplication: f32,
}

struct History {
    stamp: Stamp,
    field: Vec<Local>,
    states: Vec<Estimate>,
}

pub struct Restir {
    settings: Settings,
    patterns: Patterns,
    rng: Sampler,
    history: Option<History>,
}
impl Restir {
    /// # Errors
    /// Rejects invalid thresholds or excessive bounds.
    pub fn new(settings: Settings) -> Result<Self> {
        settings.validate()?;
        Ok(Self {
            settings,
            patterns: Patterns::new(settings),
            rng: Sampler::new(settings.seed, Sequences::uniform(Sequence::Pcg), 1)?,
            history: None,
        })
    }
    pub fn reset(&mut self) {
        self.history = None;
    }
    /// # Errors
    /// Rejects malformed input without advancing the view's history.
    pub fn run(&mut self, frame: &Frame) -> Result<&[Estimate]> {
        self.process(
            frame,
            frame.validate(self.settings.strategy)?,
            |_| unreachable!(),
        )
    }

    /// Lazy mode. Pass empty path arrays and stable 32-bit proposal keys.
    /// Evaluate a requested receiver/key at most once while it is retained.
    /// The callback must cover both the current and previous receiver fields.
    /// Return None only for paths with no support at that receiver.
    /// # Errors
    /// Invalid proposal, mixed catalog modes or malformed evaluated path.
    pub fn run_with(
        &mut self,
        frame: &Frame,
        evaluate: impl FnMut(Request) -> Option<Path>,
    ) -> Result<&[Estimate]> {
        self.process(frame, frame.check(self.settings.strategy, true)?, evaluate)
    }

    fn process(
        &mut self,
        frame: &Frame,
        stamp: Stamp,
        evaluate: impl FnMut(Request) -> Option<Path>,
    ) -> Result<&[Estimate]> {
        let s = self.settings;
        let mut lookup = Lookup {
            settings: s,
            evaluate,
        };
        let previous = self
            .history
            .as_ref()
            .filter(|h| s.history_limit > 0 && stamp.follows(h.stamp));
        let field: Vec<_> = frame
            .pixels
            .iter()
            .enumerate()
            .map(|(i, p)| Local::new(p, s, stamp.frame, position(stamp, i)))
            .collect();
        let rng = self.rng.frame(stamp.frame);
        let mut states = Vec::with_capacity(field.len());
        for (i, p) in frame.pixels.iter().enumerate() {
            let mut x = initial(p, &field[i], rng, stamp, i, &mut lookup)?;
            if let Some(h) = previous {
                let pos = position(stamp, i);
                let donor = |motion| {
                    reproject(stamp.size, pos, motion)
                        .filter(|&j| s.gate.accepts(p.surface, h.field[j].surface))
                };
                if let Some(j) = donor(p.motion).or_else(|| {
                    p.alternate
                        .filter(|_| s.uses(Enhancements::ALTERNATE))
                        .and_then(donor)
                }) {
                    let mut y = h.states[j];
                    let mut cap = s.history_limit as f32;
                    if let Some(alpha) = s.duplication {
                        cap += (1. - cap) * y.duplication.powf(alpha);
                    }
                    y.confidence = y.confidence.min(cap * x.confidence);
                    y.age = (y.age + 1).min(1 << 24);
                    let pair = Pair::new(x, y, &field[i], &h.field[j], &mut lookup)?;
                    x = pair.resolve(s, draw(rng, pos, Domain::Temporal, 0, 0));
                }
            }
            states.push(x);
        }
        if s.spatial_passes > 0 {
            let mut dst = vec![Estimate::default(); states.len()];
            for pass in 0..s.spatial_passes {
                let random = |i| draw(rng, position(stamp, i), Domain::Spatial, pass, 0);
                for i in 0..states.len() {
                    let Some(j) = self
                        .patterns
                        .neighbor(s, stamp.size, stamp.frame, pass, i)
                        .filter(|&j| s.gate.accepts(field[i].surface, field[j].surface))
                    else {
                        dst[i] = states[i];
                        continue;
                    };
                    let paired = s.uses(Enhancements::PAIRS);
                    if paired && j < i {
                        continue;
                    }
                    let pair = Pair::new(states[i], states[j], &field[i], &field[j], &mut lookup)?;
                    dst[i] = pair.resolve(s, random(i));
                    if paired {
                        dst[j] = pair.swap().resolve(s, random(j));
                    }
                }
                std::mem::swap(&mut states, &mut dst);
            }
        }
        if s.duplication.is_some() && s.history_limit > 0 {
            for i in 0..states.len() {
                states[i].duplication = duplication(&states, stamp, i);
            }
        }
        Ok(&self
            .history
            .insert(History {
                stamp,
                field,
                states,
            })
            .states)
    }
}

const fn position(stamp: Stamp, i: usize) -> [u32; 2] {
    [i as u32 % stamp.size[0], i as u32 / stamp.size[0]]
}
fn draw(rng: Sampler, p: [u32; 2], domain: Domain, pass: u32, index: u32) -> f32 {
    let Some(u) = rng.sample_1d(Address::new(p, domain).at(pass, index), 0) else {
        unreachable!("sample zero belongs to every block")
    };
    u
}
fn initial(
    p: &Pixel,
    local: &Local,
    rng: Sampler,
    stamp: Stamp,
    i: usize,
    lookup: &mut Lookup<impl FnMut(Request) -> Option<Path>>,
) -> Result<Estimate> {
    let mut stream = Stream::default();
    let n = p.proposals.len() as f32;
    for (d, proposal) in p.proposals.iter().enumerate() {
        let &Proposal::Draw { key, pdf } = proposal else {
            continue;
        };
        let Some(v) = local.at(key, lookup)? else {
            continue;
        };
        stream.offer(
            Sample {
                value: (key, v.rgb),
                target: v.target(),
                ucw: pdf.recip(),
            },
            1.,
            1. / n,
            draw(rng, position(stamp, i), Domain::Reservoir, 0, d as u32),
        )?;
    }
    let mut out = Estimate {
        confidence: n,
        ..Estimate::default()
    };
    if let Some(x) = stream.finish() {
        out.key = Some(x.value.0);
        out.weight = x.ucw;
        out.origin = i as u32;
        out.rgb = x.value.1.map(|v| v * x.ucw);
    }
    Ok(out)
}

#[derive(Clone, Copy, Default)]
struct Shift {
    state: Estimate,
    home: f32,
    destination: f32,
    away: f32,
    rgb: [f32; 3],
    shifted: [f32; 3],
}
impl Shift {
    fn new(
        state: Estimate,
        a: &Local,
        b: &Local,
        lookup: &mut Lookup<impl FnMut(Request) -> Option<Path>>,
    ) -> Result<Self> {
        let mut x = Self {
            state,
            ..Self::default()
        };
        if let Some(key) = state.key
            && let Some(v) = a.at(key, lookup)?
        {
            x.home = v.target();
            x.rgb = v.rgb;
            if let Some(u) = b.at(key, lookup)?
                && let Some(j) = v.jacobian_to(u)
            {
                x.destination = u.target();
                x.away = x.destination * j;
                x.shifted = u.rgb.map(|c| c * j);
            }
        }
        Ok(x)
    }
}
#[derive(Clone, Copy)]
struct Pair(Shift, Shift);
impl Pair {
    fn new(
        x: Estimate,
        y: Estimate,
        a: &Local,
        b: &Local,
        lookup: &mut Lookup<impl FnMut(Request) -> Option<Path>>,
    ) -> Result<Self> {
        Ok(Self(
            Shift::new(x, a, b, lookup)?,
            Shift::new(y, b, a, lookup)?,
        ))
    }
    const fn swap(self) -> Self {
        Self(self.1, self.0)
    }
    fn resolve(self, s: Settings, u: f32) -> Estimate {
        let Self(x, y) = self;
        let (a, b) = (x.state.confidence, y.state.confidence);
        let ax = share(x.home, x.away, a, b, s.defensive, true) * x.state.weight;
        let by = share(y.home, y.away, b, a, s.defensive, false) * y.state.weight;
        let (wx, wy) = (x.home * ax, y.away * by);
        let sum = wx + wy;
        let count = (a + b).min(16_777_216.);
        if sum <= 0. {
            return Estimate {
                confidence: count,
                ..Estimate::default()
            };
        }
        let pick = wy > 0. && (wx == 0. || u * sum < wy);
        let mut out = if pick { y.state } else { x.state };
        let (rgb, target) = if pick {
            (y.shifted, y.away)
        } else {
            (x.rgb, x.home)
        };
        // Remove the change of variables before storing the destination UCW.
        out.weight = if pick {
            sum / y.destination
        } else {
            sum / x.home
        };
        out.confidence = count;
        out.rgb = if s.uses(Enhancements::MARGINALIZE) {
            std::array::from_fn(|i| x.rgb[i] * ax + y.shifted[i] * by)
        } else {
            rgb.map(|v| v * (sum / target))
        };
        out
    }
}
fn duplication(states: &[Estimate], stamp: Stamp, i: usize) -> f32 {
    let x = states[i];
    if x.key.is_none() {
        return 0.;
    }
    let [col, row] = position(stamp, i);
    let [w, h] = stamp.size;
    let mut n = 0;
    for y in row.saturating_sub(8)..=(row + 8).min(h - 1) {
        for u in col.saturating_sub(8)..=(col + 8).min(w - 1) {
            let j = (y * w + u) as usize;
            let z = states[j];
            n += u32::from(j != i && z.key.is_some() && z.origin == x.origin && z.age == x.age);
        }
    }
    n as f32 / 288.
}
