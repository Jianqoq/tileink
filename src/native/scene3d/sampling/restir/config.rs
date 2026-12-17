use super::{
    super::reuse::{Gate, Surface},
    Path, Result, invalid,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Strategy {
    /// Identity shift for directly sampled endpoints.
    Direct,
    /// Low-level reference for secondary reconnection tests.
    #[doc(hidden)]
    Indirect,
    /// Low-level reference for fixed replay tests.
    #[doc(hidden)]
    Path,
    /// Unified direct and indirect sampling with dual footprint tests.
    Enhanced,
}

/// Independent switches for Enhanced. Each disabled feature falls back
/// to its PT counterpart without changing the random stream addresses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Enhancements(u32);
impl Enhancements {
    pub const PAIRS: Self = Self(1);
    pub const FOOTPRINTS: Self = Self(2);
    pub const FORCE_NEE: Self = Self(4);
    pub const ALTERNATE: Self = Self(8);
    pub const MARGINALIZE: Self = Self(16);
    pub const ALL: Self = Self(31);
    #[must_use]
    pub const fn contains(self, flag: Self) -> bool {
        self.0 & flag.0 == flag.0
    }
    pub(in crate::native::scene3d::sampling) const fn bits(self) -> u32 {
        self.0
    }
    #[must_use]
    pub const fn without(self, mask: Self) -> Self {
        Self(self.0 & !mask.0)
    }
}
/// Changing these values constructs a new view and discards stale history.
#[derive(Clone, Copy, Debug)]
pub struct Settings {
    pub strategy: Strategy,
    pub enhancements: Enhancements,
    /// Group sparse prefix jobs by depth. Inline replay gives identical
    /// estimates and can be faster for cheap, short prefixes.
    pub compact_replay: bool,
    pub seed: u32,
    pub gate: Gate,
    pub history_limit: u32,
    pub spatial_passes: u32,
    pub radius: f32,
    pub min_roughness: f32,
    pub min_distance: f32,
    /// Minimum footprint as a multiple of the primary footprint.
    pub footprint_scale: f32,
    /// Power-curve exponent. None disables sample-dependent confidence.
    pub duplication: Option<f32>,
    /// Defensive MIS fraction reserved for the canonical sample.
    pub defensive: f32,
}
impl Settings {
    #[must_use]
    pub fn new(strategy: Strategy) -> Self {
        Self {
            strategy,
            enhancements: Enhancements::ALL,
            compact_replay: false,
            seed: 31,
            gate: Gate::default(),
            history_limit: 20,
            spatial_passes: 2,
            radius: 4.,
            min_roughness: 0.1,
            min_distance: 0.02,
            footprint_scale: 0.0002,
            duplication: (strategy == Strategy::Enhanced).then_some(0.1),
            defensive: 0.,
        }
    }
    pub(super) fn uses(self, mask: Enhancements) -> bool {
        self.strategy == Strategy::Enhanced && self.enhancements.contains(mask)
    }
    pub(in crate::native::scene3d::sampling) fn validate(self) -> Result<()> {
        if !self.gate.relative_depth.is_finite()
            || self.gate.relative_depth < 0.
            || !(-1.0..=1.).contains(&self.gate.min_cosine)
            || !(0.8..=24.).contains(&self.radius)
            || !(0.0..=1.).contains(&self.min_roughness)
            || !self.min_distance.is_finite()
            || self.min_distance < 0.
            || !(self.footprint_scale > 0. && self.footprint_scale.is_finite())
            || !(0.0..=1.).contains(&self.defensive)
            || self.history_limit > 65536
            || self.spatial_passes > 8
            || self.duplication.is_some_and(|d| !d.is_finite() || d <= 0.)
        {
            return invalid("invalid ReSTIR settings");
        }
        Ok(())
    }
}

/// A proposal is one draw from the complete local mixture. Include the
/// probability of choosing the path family and of surviving roulette.
/// A terminated draw contributes to M with zero mass.
#[derive(Clone, Copy, Debug)]
pub enum Proposal {
    Draw { key: u32, pdf: f32 },
    Terminated,
}

/// Paths at a common key must describe the same replay stream or endpoint
/// across all pixels and frames of a generation.
///
/// A missing path has no
/// support in this pixel's domain, even when another pixel can see it.
#[derive(Clone, Debug)]
pub struct Pixel {
    pub surface: Surface,
    pub motion: [f32; 2],
    pub alternate: Option<[f32; 2]>,
    pub primary_footprint: f32,
    pub paths: Vec<Option<Path>>,
    pub proposals: Vec<Proposal>,
}

#[derive(Clone, Debug)]
pub struct Frame {
    pub size: [u32; 2],
    pub number: u32,
    /// Bump on camera cuts, path-key remapping or changes to the estimator.
    pub generation: u32,
    pub pixels: Vec<Pixel>,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Stamp {
    pub size: [u32; 2],
    pub frame: u32,
    pub generation: u32,
    pub keys: u32,
}
impl Stamp {
    pub fn follows(self, previous: Self) -> bool {
        self == Self {
            frame: previous.frame.wrapping_add(1),
            ..previous
        }
    }
}
impl Frame {
    pub(super) fn validate(&self, mode: Strategy) -> Result<Stamp> {
        self.check(mode, false)
    }
    pub(super) fn check(&self, mode: Strategy, sparse: bool) -> Result<Stamp> {
        let [w, h] = self.size;
        let n = self.pixels.len();
        if w.checked_mul(h).map(|i| i as usize) != Some(n) || n == 0 || n > 1 << 24 {
            return invalid("invalid ReSTIR extent");
        }
        let keys = self.pixels[0].paths.len();
        if sparse != (keys == 0) || keys > 65536 {
            return invalid("invalid path catalog size");
        }
        for p in &self.pixels {
            if p.paths.len() != keys
                || !(1..=65536).contains(&p.proposals.len())
                || !p.primary_footprint.is_finite()
                || p.primary_footprint <= 0.
                || !Gate::default().accepts(p.surface, p.surface)
            {
                return invalid("invalid pixel, primary footprint or proposal count");
            }
            for path in p.paths.iter().flatten() {
                path.validate(mode)?;
            }
            for &draw in &p.proposals {
                if let Proposal::Draw { key, pdf } = draw
                    && ((!sparse && key as usize >= keys) || !pdf.is_normal() || pdf <= 0.)
                {
                    return invalid("invalid proposal key or density");
                }
            }
        }
        Ok(Stamp {
            size: self.size,
            frame: self.number,
            generation: self.generation,
            keys: keys as u32,
        })
    }
}
