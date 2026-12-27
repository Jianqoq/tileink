//! Per-viewport controls for live paths. Table widths, packed addresses and the
//! minimum global light support are implementation invariants, not knobs.
use super::{Result, invalid};
use std::fmt::Write as _;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PathTuning {
    pub roulette: RouletteTuning,
    pub nee_at: NeeAtTuning,
    pub orca: OrcaTuning,
    pub sharc: SharcTuning,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RouletteTuning {
    /// Additional protected indirect vertices (0..=31). The first receiver
    /// shortcut is also deferred. Never shortens a transmission exemption.
    pub delay: u32,
    /// Minimum probability of keeping a live continuation, in (0, 1].
    pub minimum_survival: f32,
}
impl Default for RouletteTuning {
    fn default() -> Self {
        Self {
            delay: 0,
            minimum_survival: 0.125,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NeeAtTuning {
    /// Total proposals per ordinary reservoir, 2..=8. One visibility query.
    pub candidates: u32,
    /// Maximum proposals drawn locally (0..=3), including a spatial proposal
    /// if available. The renderer always reserves at least one global draw.
    pub local_candidates: u32,
    /// Propose a light from the receiver's world cell when available.
    pub spatial: bool,
    /// Maximum ray footprint divided by path length for carrying the tile
    /// distribution into the next vertex (0..=1).
    pub footprint: f32,
    /// Exponent applied to inverse global probability in the learning signal
    /// only (0..=1). Neither emitted energy nor the estimator is reweighted.
    pub feedback: f32,
}
impl Default for NeeAtTuning {
    fn default() -> Self {
        Self {
            candidates: 5,
            local_candidates: 3,
            spatial: true,
            footprint: 0.3,
            feedback: 0.65,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OrcaTuning {
    /// Zero chooses 2 reconstruction or 5 general levels. Otherwise 1..=5.
    pub levels: u32,
    /// Perceptual roughness threshold on otherwise eligible receivers (0..=1).
    pub min_roughness: f32,
    /// Valid same-frame observations needed in one cell, 1..=32.
    pub min_samples: u32,
}
impl Default for OrcaTuning {
    fn default() -> Self {
        Self {
            levels: 0,
            min_roughness: 0.35,
            min_samples: 1,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SharcTuning {
    /// Standalone update budget, one path per side² pixels (side 2..=32).
    /// Joint updates instead follow the ORCA seed budget.
    pub update_side: u32,
    /// Age cap for blending history (1..=64 frames).
    pub accumulation: u32,
    /// Evict after this many frames without updates (1..=255).
    pub max_idle: u32,
}
impl Default for SharcTuning {
    fn default() -> Self {
        Self {
            update_side: 8,
            accumulation: 10,
            max_idle: 64,
        }
    }
}

impl PathTuning {
    /// Check an entire edit before changing any live state.
    /// # Errors
    /// Rejects non-finite values and values outside each documented range.
    pub fn validate(&self) -> Result<()> {
        let r = self.roulette;
        if r.delay > 31
            || !(r.minimum_survival.is_normal()
                && r.minimum_survival > 0.
                && r.minimum_survival <= 1.)
        {
            return Err(invalid("invalid path roulette tuning"));
        }
        let n = self.nee_at;
        if !(2..=8).contains(&n.candidates)
            || n.local_candidates > 3
            || !(0.0..=1.).contains(&n.footprint)
            || !(0.0..=1.).contains(&n.feedback)
        {
            return Err(invalid("invalid NEE-AT proposal budget or feedback"));
        }
        let c = self.orca;
        if c.levels > 5
            || !(1..=32).contains(&c.min_samples)
            || !(0.0..=1.).contains(&c.min_roughness)
        {
            return Err(invalid("invalid ORCA tuning"));
        }
        let h = self.sharc;
        if !(2..=32).contains(&h.update_side)
            || !(1..=64).contains(&h.accumulation)
            || !(1..=255).contains(&h.max_idle)
        {
            return Err(invalid("invalid SHaRC update or lifetime"));
        }
        Ok(())
    }

    pub(super) fn variant(self, roulette: bool, nee: bool, orca: bool) -> Variant {
        let n = if nee {
            self.nee_at
        } else {
            NeeAtTuning::default()
        };
        let c = if orca {
            self.orca
        } else {
            OrcaTuning::default()
        };
        // Two bits carry the tile draw count across a hit queue cut.
        Variant {
            candidates: n.candidates,
            local: n.local_candidates.min(n.candidates - 1),
            spatial: n.spatial,
            levels: c.levels,
            roulette: roulette && self.roulette != RouletteTuning::default(),
            feedback: n.footprint != 0.3 || n.feedback != 0.65,
            lookup: c.min_roughness != 0.35 || c.min_samples != 1,
        }
    }

    pub(super) fn write_constants(self, variant: Variant, raw: &mut Vec<[u32; 4]>) {
        if variant.roulette || variant.feedback {
            // Row 23 is the gap before the optional projection and program.
            raw.resize(24, [0; 4]);
            raw[23] = [
                self.roulette.minimum_survival.to_bits(),
                self.roulette.delay,
                self.nee_at.footprint.to_bits(),
                self.nee_at.feedback.to_bits(),
            ];
        }
        if variant.lookup {
            raw[4][3] = self.orca.min_samples;
            raw[22][3] = self.orca.min_roughness.powi(4).to_bits();
        }
    }
}

// Scalar changes reuse a compiled variant. Only structural choices belong
// in the key. The unmodified defaults retain the original constant fast path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "Independent shader specializations"
)]
pub(super) struct Variant {
    candidates: u32,
    local: u32,
    spatial: bool,
    levels: u32,
    roulette: bool,
    feedback: bool,
    lookup: bool,
}
impl Variant {
    pub(super) fn define(self, source: &mut String) {
        if self.roulette {
            source.push_str("#define TI_TUNE_ROULETTE 1\n");
        }
        if self.feedback {
            source.push_str("#define TI_TUNE_FEEDBACK 1\n");
        }
        if self.lookup {
            source.push_str("#define TI_TUNE_ORCA 1\n");
        }
        if self.levels > 0 {
            let _ = writeln!(source, "#define TI_ORCA_LEVELS {}u", self.levels);
        }
        if !self.spatial {
            source.push_str("#define TI_SKIP_SPATIAL 1\n");
        }
        if self.candidates != 5 || self.local != 3 {
            let _ = writeln!(
                source,
                "#define TI_AT_DRAWS {}u\n#define TI_AT_TILE_DRAWS {}u",
                self.candidates, self.local
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_tuning_preserves_defaults_and_support() {
        let mut t = PathTuning::default();
        t.validate().unwrap();
        let default = t.variant(true, true, true);
        let mut defines = String::new();
        default.define(&mut defines);
        let mut raw = vec![[0; 4]; 23];
        t.write_constants(default, &mut raw);
        assert!(defines.is_empty());
        assert_eq!(raw, vec![[0; 4]; 23]);
        for draws in 2..=8 {
            for slots in 0..=3 {
                t.nee_at.candidates = draws;
                t.nee_at.local_candidates = slots;
                for spatial in [false, true] {
                    t.nee_at.spatial = spatial;
                    t.validate().unwrap();
                    let v = t.variant(false, true, false);
                    assert!(v.local < draws && v.local <= slots);
                    // A receiver proposal can replace a tile draw or one
                    // global draw. It must never remove all global support.
                    assert!(draws > v.local.max(u32::from(spatial)));
                }
            }
        }
        t.orca.min_samples = 8;
        t.roulette.delay = 2;
        assert_eq!(t.variant(false, false, false), default);
        t.write_constants(t.variant(true, true, true), &mut raw);
        assert_eq!(raw[23][1], 2);
        assert_eq!(raw[4][3], 8);
        assert!((f32::from_bits(raw[22][3]) - 0.01500625).abs() < 1e-7);
    }

    #[test]
    fn path_tuning_rejects_invalid_drafts() {
        for f in [
            |t: &mut PathTuning| t.roulette.minimum_survival = f32::NAN,
            |t: &mut PathTuning| t.roulette.minimum_survival = 0.,
            |t: &mut PathTuning| t.nee_at.candidates = 1,
            |t: &mut PathTuning| t.nee_at.local_candidates = 4,
            |t: &mut PathTuning| t.nee_at.feedback = f32::INFINITY,
            |t: &mut PathTuning| t.orca.min_samples = 0,
            |t: &mut PathTuning| t.orca.levels = 6,
            |t: &mut PathTuning| t.sharc.accumulation = 0,
            |t: &mut PathTuning| t.sharc.max_idle = 65536,
            |t: &mut PathTuning| t.sharc.update_side = 1,
        ] {
            let mut t = PathTuning::default();
            f(&mut t);
            assert!(t.validate().is_err());
        }
    }
}
