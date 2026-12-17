//! One path-space plan per output. Direct and Enhanced can propose the
//! same zero-bounce path. Pool their draws before resampling, never sum
//! two independently normalized answers for the same path.
use super::{EnhancedLights, Result, invalid};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum LightStrategy {
    #[default]
    Direct,
    /// One BSDF-sampled indirect relay, seeded at the primary receiver.
    Indirect,
    /// Replay a sampled, strictly positive prefix in random-number space.
    Path {
        max_bounces: u32,
    },
    Enhanced(EnhancedLights),
}

/// The last connection to the emitter is not a bounce.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CandidateBudget {
    /// Uniform length among all allowed bounce counts.
    Fixed(u32),
    /// Disjoint zero-bounce and positive-bounce strata.
    Split { direct: u32, indirect: u32 },
    /// Balance MIS for a direct proposal and an overlapping uniform one.
    Combined { direct: u32, enhanced: u32 },
    /// Per-pixel count and allocation. Reserve max addresses per pixel.
    Adaptive { min: u32, max: u32 },
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum PrefixProposal {
    /// Reconnect to an area sample on the final relay.
    #[default]
    Reconnect,
    /// Replay a uniform hemisphere at each vertex.
    Hemisphere,
    /// Use this proposal at every scattering vertex.
    Material(Scatter),
    /// Evaluate the actual hit including textures at every scattering vertex.
    Surface,
}

/// A directional proposal, not a BSDF evaluation. Roughness is perceptual.
/// Dielectric eta is incident IOR / transmitted IOR.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Scatter {
    #[default]
    Lambert,
    Ggx {
        roughness: f32,
    },
    Mirror,
    Dielectric {
        eta: f32,
    },
    Layered {
        metallic: f32,
        roughness: f32,
        coat: f32,
        coat_roughness: f32,
        transmission: f32,
        eta: f32,
    },
}
impl Scatter {
    pub(super) fn encode(self) -> Result<[[u32; 4]; 2]> {
        let (kind, factors, transmission, eta): (u32, [f32; 4], f32, f32) = match self {
            Self::Lambert => (0, [0.; 4], 0., 1.),
            Self::Ggx { roughness } => (1, [1., roughness, 0., 0.], 0., 1.),
            Self::Mirror => (2, [0.; 4], 0., 1.),
            Self::Dielectric { eta } => (3, [0.; 4], 1., eta),
            Self::Layered {
                metallic,
                roughness,
                coat,
                coat_roughness,
                transmission,
                eta,
            } => (
                4,
                [metallic, roughness, coat, coat_roughness],
                transmission,
                eta,
            ),
        };
        if !factors
            .into_iter()
            .chain([transmission])
            .all(|x| (0.0..=1.0).contains(&x))
            || !(0.01..=100.).contains(&eta)
        {
            return Err(invalid("invalid scattering proposal"));
        }
        Ok([
            factors.map(f32::to_bits),
            [kind, transmission.to_bits(), eta.to_bits(), 0],
        ])
    }
}
impl CandidateBudget {
    pub(super) fn encode(self, lo: u32, hi: u32, remaining: u32) -> Result<[u32; 4]> {
        if lo > hi || hi > 7 {
            return Err(invalid("invalid bounce domain"));
        }
        let limit = remaining.min(64);
        let (mode, n, k) = match self {
            Self::Fixed(n) => (0, n, 0),
            Self::Split { direct, indirect }
                if (direct > 0) == (lo == 0) && (indirect > 0) == (hi > 0) =>
            {
                (1, direct.saturating_add(indirect), direct)
            }
            Self::Combined { direct, enhanced }
                if lo == 0 && hi > 0 && direct > 0 && enhanced > 0 =>
            {
                (2, direct.saturating_add(enhanced), direct)
            }
            Self::Adaptive { min, max }
                if min > 0 && min <= max && (lo > 0 || hi == 0 || min >= 2) =>
            {
                (3, max, min)
            }
            _ => {
                return Err(invalid(
                    "candidate allocation leaves a path family uncovered",
                ));
            }
        };
        if n == 0 || n > limit {
            return Err(invalid("candidate allocation exceeds block"));
        }
        Ok([mode, n, k, lo + 1])
    }
}
