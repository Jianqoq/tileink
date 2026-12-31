//! Full-resolution spatial reconstruction and per-signal NRD settings.
use super::{NrdSettings, Result, invalid};

/// User controls for hybrid denoising.
///
/// Select each filter separately in `Settings`. Spatial parameters also
/// apply on fallback. AO is spatial only. A radius of zero disables its filter.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct FilterSettings {
    pub nrd: NrdSettings,
    pub shadow: ShadowFilter,
    pub direct: DiffuseFilter,
    pub ao: AoFilter,
    pub reflection: ReflectionFilter,
    /// Mix nearby traced probes into the indirect diffuse sample before RELAX.
    /// Defaults to off. Enable it for the original geometry-aware spatial
    /// prefilter. Larger `direct` radii increase the number of taps.
    pub local_probe_mix: bool,
}

// Rows 25..=33 are point-program parameters and count. Store the filter
// snapshot before the variable-length point table.
pub(super) const FILTER_START: usize = 34;
const FILTER_ROWS: usize = 7;
pub(super) const TABLE_START: usize = FILTER_START + FILTER_ROWS;

impl FilterSettings {
    /// Check all ranges and relationships, including inactive signals.
    ///
    /// # Errors
    /// Returns an invalid-input error for unsupported values, frame counts
    /// in the wrong order, or inverted filter radii.
    pub fn validate(&self) -> Result<()> {
        if !self.nrd.valid() {
            return Err(invalid("invalid NRD limits, history lengths or blur radii"));
        }
        if !self.shadow.valid()
            || !self.direct.valid()
            || !self.ao.valid()
            || !self.reflection.valid()
        {
            return Err(invalid("invalid spatial reconstruction settings"));
        }
        Ok(())
    }

    /// Current-frame support for the two demodulated signals. Negative means
    /// bypass. A zero diffuse radius still allows the isolated-peak check.
    pub(super) fn support_radii(&self) -> [f32; 2] {
        let nrd = self.nrd;
        // A wide gather must never mix the raw and filtered halves of a split.
        if nrd.common.split_screen > 0. {
            return [-1.; 2];
        }
        [
            (nrd.relax.anti_firefly, nrd.relax.prepass_radius),
            (nrd.reblur.anti_firefly, nrd.reblur.prepass_radius),
        ]
        .map(|(enabled, radius)| if enabled { radius } else { -1. })
    }

    pub(super) fn rows(&self) -> [[u32; 4]; FILTER_ROWS] {
        let s = self.shadow;
        let d = self.direct;
        let a = self.ao;
        let r = self.reflection;
        let b = self.nrd.reblur;
        [
            [s.radius as f32, s.normal_cos, s.plane_pixels, s.falloff].map(f32::to_bits),
            [d.radius as f32, d.normal_cos, d.plane_pixels, d.falloff].map(f32::to_bits),
            [a.radius as f32, a.normal_cos, a.plane_pixels, a.falloff].map(f32::to_bits),
            [
                r.radius as f32,
                r.normal_cos,
                r.roughness_delta,
                r.metal_delta,
            ]
            .map(f32::to_bits),
            [
                r.min_radius,
                r.roughness_scale,
                r.depth_scale,
                r.normal_power,
            ]
            .map(f32::to_bits),
            [
                self.nrd.common.range,
                b.distance_base,
                b.distance_depth,
                b.distance_gloss,
            ]
            .map(f32::to_bits),
            [
                s.min_radius.to_bits(),
                b.reconstruction as u32,
                u32::from(self.nrd.needs_classes()),
                0,
            ],
        ]
    }
}

/// Spatial · Shadows controls.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShadowFilter {
    /// Pixel radius of the neighborhood. A larger radius reads more pixels. Range: 1–8.
    pub radius: u32,
    /// Minimum normal dot product. Higher values preserve sharper creases. Range: 0–0.999.
    pub normal_cos: f32,
    /// Limit distance from the receiver plane in pixel widths. Range: 0.01–8.
    pub plane_pixels: f32,
    /// Increase to give less weight to distant samples. Range: 0–16.
    pub falloff: f32,
    /// Keep the original visibility for penumbrae narrower than this in pixels. Range: 0.01–8.
    pub min_radius: f32,
}

impl Default for ShadowFilter {
    fn default() -> Self {
        Self {
            radius: 3,
            normal_cos: 0.9,
            plane_pixels: 1.0,
            falloff: 2.0,
            min_radius: 0.5,
        }
    }
}

impl ShadowFilter {
    fn valid(self) -> bool {
        (1..=8).contains(&self.radius)
            && (0.0..=0.999).contains(&self.normal_cos)
            && (0.01..=8.0).contains(&self.plane_pixels)
            && (0.0..=16.0).contains(&self.falloff)
            && (0.01..=8.0).contains(&self.min_radius)
            && self.min_radius <= self.radius as f32
    }
}

/// Spatial · Direct diffuse controls.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DiffuseFilter {
    /// Pixel radius of the neighborhood. A larger radius reads more pixels. Range: 1–8.
    pub radius: u32,
    /// Minimum normal dot product. Higher values preserve sharper creases. Range: 0–0.999.
    pub normal_cos: f32,
    /// Limit distance from the receiver plane in pixel widths. Range: 0.01–8.
    pub plane_pixels: f32,
    /// Increase to give less weight to distant samples. Range: 0–16.
    pub falloff: f32,
}

impl Default for DiffuseFilter {
    fn default() -> Self {
        Self {
            radius: 2,
            normal_cos: 0.9,
            plane_pixels: 1.0,
            falloff: 0.25,
        }
    }
}

impl DiffuseFilter {
    fn valid(self) -> bool {
        (1..=8).contains(&self.radius)
            && (0.0..=0.999).contains(&self.normal_cos)
            && (0.01..=8.0).contains(&self.plane_pixels)
            && (0.0..=16.0).contains(&self.falloff)
    }
}

/// Spatial · Ambient occlusion controls.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AoFilter {
    /// Pixel radius of the neighborhood. A larger radius reads more pixels. Range: 0–8.
    pub radius: u32,
    /// Minimum normal dot product. Higher values preserve sharper creases. Range: 0–0.999.
    pub normal_cos: f32,
    /// Limit distance from the receiver plane in pixel widths. Range: 0.01–8.
    pub plane_pixels: f32,
    /// Increase to give less weight to distant samples. Range: 0–16.
    pub falloff: f32,
}

impl Default for AoFilter {
    fn default() -> Self {
        Self {
            radius: 2,
            normal_cos: 0.9,
            plane_pixels: 1.0,
            falloff: 0.25,
        }
    }
}

impl AoFilter {
    fn valid(self) -> bool {
        self.radius <= 8
            && (0.0..=0.999).contains(&self.normal_cos)
            && (0.01..=8.0).contains(&self.plane_pixels)
            && (0.0..=16.0).contains(&self.falloff)
    }
}

/// Spatial · Reflections controls.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReflectionFilter {
    /// Radius in pixels for filling missing rays or filtering reflections. Range: 1–8.
    pub radius: u32,
    /// Reject reflection neighbors below this normal dot product. Range: 0–0.999.
    pub normal_cos: f32,
    /// Maximum roughness difference between neighboring pixels. Range: 0–1.
    pub roughness_delta: f32,
    /// Maximum metallic difference between neighboring pixels. Range: 0–1.
    pub metal_delta: f32,
    /// Minimum filter width in pixels for smooth reflections. Range: 0.01–8.
    pub min_radius: f32,
    /// Control how rapidly filtering widens with roughness. Range: 0–16.
    pub roughness_scale: f32,
    /// Control depth tolerance in pixel widths. Range: 0.01–16.
    pub depth_scale: f32,
    /// Higher values reduce mixing between different orientations on curved surfaces. Range: 0–512.
    pub normal_power: f32,
}

impl Default for ReflectionFilter {
    fn default() -> Self {
        Self {
            radius: 2,
            normal_cos: 0.95,
            roughness_delta: 0.1,
            metal_delta: 0.15,
            min_radius: 0.75,
            roughness_scale: 3.0,
            depth_scale: 2.0,
            normal_power: 64.0,
        }
    }
}

impl ReflectionFilter {
    fn valid(self) -> bool {
        (1..=8).contains(&self.radius)
            && (0.0..=0.999).contains(&self.normal_cos)
            && (0.0..=1.0).contains(&self.roughness_delta)
            && (0.0..=1.0).contains(&self.metal_delta)
            && (0.01..=8.0).contains(&self.min_radius)
            && (0.0..=16.0).contains(&self.roughness_scale)
            && (0.01..=16.0).contains(&self.depth_scale)
            && (0.0..=512.0).contains(&self.normal_power)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hybrid_signal_support_obeys_independent_anti_firefly_switches_and_split() {
        let mut f = FilterSettings::default();
        f.nrd.relax.prepass_radius = 7.25;
        f.nrd.reblur.prepass_radius = 19.5;
        assert_eq!(f.support_radii(), [7.25, 19.5]);
        f.nrd.relax.anti_firefly = false;
        assert_eq!(f.support_radii(), [-1., 19.5]);
        f.nrd.relax.anti_firefly = true;
        f.nrd.reblur.anti_firefly = false;
        f.nrd.relax.prepass_radius = 0.;
        assert_eq!(f.support_radii(), [0., -1.]);
        f.nrd.reblur.anti_firefly = true;
        f.nrd.common.split_screen = 0.5;
        assert_eq!(f.support_radii(), [-1.; 2]);
    }

    #[test]
    fn hybrid_denoisers_validate_linked_controls_and_preserve_signal_units() {
        let mut f = FilterSettings::default();
        f.validate().unwrap();
        assert_eq!(f.rows()[5].map(f32::from_bits), [65000., 3., 0.1, 20.]);
        f.nrd.reblur.distance_depth = f32::NAN;
        assert!(f.validate().is_err());
        f = FilterSettings::default();
        f.nrd.relax.iterations = 1;
        assert!(f.validate().is_err());
        f.nrd.relax.iterations = 8;
        f.nrd.relax.fast_frames = 3;
        assert!(f.validate().is_err());
        f.nrd.relax.repair_frames = 2;
        f.nrd.reblur.max_radius = 0.5;
        assert!(f.validate().is_err());
        f.nrd.reblur.min_radius = 0.5;
        f.nrd.reblur.responsive_frames = 4;
        assert!(f.validate().is_err());
        f.nrd.reblur.responsive_frames = 0;
        f.nrd.sigma.stabilization_frames = 8;
        assert!(f.validate().is_err());
        f.nrd.sigma.stabilization_frames = 0;
        f.reflection.normal_cos = 1.;
        assert!(f.validate().is_err());
        f.reflection.normal_cos = 0.5;
        f.ao.radius = 0;
        f.validate().unwrap();
    }
}
