//! Settings describe intent. Report the actual backend and fallbacks per frame.
use super::{Light, LightKind, Result, invalid, pbr};

/// Hardware means native inline triangle queries. Software uses GPU compute.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Intersection {
    #[default]
    Auto,
    Hardware,
    Software,
}

impl Intersection {
    pub(super) fn resolve(self, native: bool) -> Result<Self> {
        match (self, native) {
            (Self::Hardware, false) => Err(invalid("hybrid hardware ray queries unavailable")),
            (Self::Auto, true) => Ok(Self::Hardware),
            (Self::Auto, false) => Ok(Self::Software),
            _ => Ok(self),
        }
    }
}

/// Only this light goes to the single-light visibility filter. Indices
/// refer to the original analytic light list, including disabled entries.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum KeyLight {
    #[default]
    FirstDirectional,
    Directional(usize),
    None,
}
impl KeyLight {
    pub(super) fn split(self, sources: &[Light]) -> Result<(Option<Light>, Vec<Light>)> {
        let directional = |s: &&Light| matches!(s.kind, LightKind::Directional { .. });
        let index = match self {
            Self::FirstDirectional => sources
                .iter()
                .position(|s| directional(&s) && s.emission != [0.; 3]),
            Self::Directional(i) if sources.get(i).as_ref().is_some_and(directional) => Some(i),
            Self::Directional(_) => return Err(invalid("hybrid key must be a directional light")),
            Self::None => None,
        };
        let mut rest = sources.to_vec();
        let key = index.map(|i| rest.remove(i));
        if let Some(light) = key {
            light.pack()?;
        }
        Ok((key, rest))
    }
}

/// `ReSTIR` DI operates on the remaining analytic emitters, mesh lights and sky.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Direct {
    pub key: KeyLight,
    /// Angular radius in radians. Zero produces a hard directional shadow.
    pub angular_radius: f32,
    /// Budget per primary receiver. In the unpooled sampler, when all
    /// analytic lights have zero radius and fit alongside any residual
    /// sources, each gets one exact shadow connection. The remaining
    /// candidates resample mesh lights and the environment.
    pub candidates: u32,
    /// Maximum previous proposals in units of current frames. Zero disables temporal reuse.
    pub history: u32,
    /// Number of neighbors. Zero disables spatial reuse.
    pub neighbors: u32,
    pub spatial_radius: f32,
}
impl Default for Direct {
    fn default() -> Self {
        Self {
            key: KeyLight::FirstDirectional,
            angular_radius: 0.,
            candidates: 4,
            history: 8,
            neighbors: 4,
            spatial_radius: 12.,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u32)]
pub enum ViewMode {
    #[default]
    Beauty,
    LinearDepth,
    Normal,
    Albedo,
    Roughness,
    Motion,
    Emission,
    KeyVisibility,
    BlockerDistance,
    Direct,
    Reuse,
    Indirect,
    Contact = 13,
    Reflections,
    ReflectionSource,
    Transmission,
    Material,
}

/// Screen-space contact shadow settings in world units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Occlusion {
    /// Short screen-space search along the key light. Zero disables it.
    pub contact: f32,
    pub thickness: f32,
}
impl Default for Occlusion {
    fn default() -> Self {
        Self {
            contact: 0.,
            thickness: 0.05,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reflections {
    /// Set to zero to trace every eligible ray against the scene.
    pub screen_steps: u32,
    pub thickness: f32,
    pub max_roughness: f32,
    /// Rays per pixel on rough surfaces. Mirrors retain full coverage.
    pub min_rate: f32,
    /// Maximum sheets or entered closed layers along an optical path.
    /// A matched exit is part of its layer. Internal reflection changes
    /// direction without consuming a layer. Zero disables transmission.
    pub transmission_layers: u32,
    /// Optional maximum number of consecutive camera-side optical
    /// events, including the first reflection, matched exits and total
    /// internal reflection. With indirect lighting, the remaining depth
    /// after each interface also bounds the order of scattering in the
    /// following homogeneous segment. Direct scattering remains enabled.
    /// `None` retains the finite walk bound derived from `transmission_layers`.
    pub max_optical_bounces: Option<std::num::NonZeroU32>,
}
impl Default for Reflections {
    fn default() -> Self {
        Self {
            screen_steps: 32,
            thickness: 0.05,
            max_roughness: 0.85,
            min_rate: 0.25,
            transmission_layers: 4,
            max_optical_bounces: None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AntiAliasing {
    Off,
    #[default]
    /// Built-in temporal super-resolution, including native-resolution AA.
    Tsr,
    /// DLAA, FSR Native AA or a scaled DLSS / FSR preset. Uses the same
    /// input-size policy as raster PBR. Use Off to disable reconstruction.
    SuperResolution(crate::scene3d::SuperResolution),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Denoiser {
    Off,
    /// Legacy setting. Requests NRD on the same channel.
    Spatial,
    #[default]
    Nrd,
}

/// Screen-space reuse of traced diffuse GI candidates with the local RTXDI SDK.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RestirGi {
    /// Zero uses only the current frame's new candidate.
    pub history: u32,
    /// Number of spatial candidates, from zero through eight.
    pub neighbors: u32,
    pub spatial_radius: f32,
    /// Number of diffuse segments, starting at the camera-visible surface.
    pub bounces: u32,
    /// Opt in to bounded Russian roulette after the first candidate hit.
    /// Fewer continuation rays can increase the variance of the suffix.
    pub continuation_roulette: bool,
}

impl Default for RestirGi {
    fn default() -> Self {
        Self {
            history: 8,
            neighbors: 1,
            spatial_radius: 12.,
            bounces: 2,
            continuation_roulette: false,
        }
    }
}

/// Joint same-frame ORCA reconstruction and persistent world-space `SHaRC` updates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OrcaSharc {
    pub seed_percent: f32,
    pub voxel_size: f32,
    pub bounces: u32,
}

impl Default for OrcaSharc {
    fn default() -> Self {
        use super::super::RadianceCache;
        Self {
            seed_percent: RadianceCache::DEFAULT_ORCA_SEED_PERCENT,
            voxel_size: RadianceCache::DEFAULT_ORCA_VOXEL_SIZE,
            bounces: 2,
        }
    }
}

/// Use the optional NVIDIA RTXGI network for diffuse indirect terminal radiance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NrcGi {
    pub bounces: u32,
    /// Trace normally until the network has received this many training frames.
    pub training_frames: u32,
    /// Trace alternating pixels with checkerboard REBLUR in the Beauty view.
    /// Falls back to full-rate tracing when the diffuse filter cannot reconstruct it.
    pub checkerboard: bool,
}

impl Default for NrcGi {
    fn default() -> Self {
        Self {
            bounces: 2,
            training_frames: 16,
            checkerboard: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub intersection: Intersection,
    pub direct: Direct,
    /// When present, selects RTXDI `ReSTIR` GI for diffuse indirect light.
    pub restir_gi: Option<RestirGi>,
    /// When present, selects the joint cache for diffuse indirect light.
    pub orca_sharc: Option<OrcaSharc>,
    /// When available, selects the NVIDIA neural cache for diffuse indirect light.
    pub nrc: Option<NrcGi>,
    /// Optional guaranteed streaming region, [min, max] in scene coordinates.
    /// Reserve it at NRC startup while retaining the live scene's feature scale.
    pub nrc_streaming_bounds: Option<[[f32; 3]; 2]>,
    /// Reduce diffuse continuation behind thin sheets and open interfaces
    /// in guided per-pixel GI.
    /// The caller may adapt this between frames without resetting history.
    /// None keeps the regular pass. Some(0) preserves full continuation;
    /// Some(1) permits direct-only diffuse lighting at high glass coverage.
    pub glass_diffuse_reduction: Option<f32>,
    /// Opaque rough-reflection admission rate, with specular hit reconstruction.
    /// Leaves the glass lobe selection and the rest of the optics policy intact.
    pub adaptive_reflection_rate: Option<f32>,
    /// Upper bound on survival after the first diffuse ReSTIR GI segment.
    /// Surviving paths compensate by the inverse probability.
    pub adaptive_gi_continuation: Option<f32>,
    /// Memory ceiling in MiB for the deferred diffuse queue behind open
    /// refractive interfaces. Zero keeps each path in its original dispatch.
    pub rear_matte_queue_mib: u32,
    pub reflections: Option<Reflections>,
    pub occlusion: Occlusion,
    pub shadows: Denoiser,
    pub specular: Denoiser,
    /// Filter diffuse reservoir lighting. When available, RELAX also filters
    /// the indirect diffuse signal in the combined view. The spatial fallback
    /// filters reservoir lighting only.
    pub diffuse: Denoiser,
    /// Per-filter controls for NRD and local reconstruction.
    pub filters: super::FilterSettings,
    pub anti_aliasing: AntiAliasing,
    /// Linear shading scale (0.5..=1) for explicit TSR only. SDK presets
    /// choose their own extent. Diagnostic views always shade at native.
    pub tsr_scale: f32,
    pub view: ViewMode,
    pub environment: [f32; 3],
    pub exposure: f32,
    pub display: pbr::RayDisplay,
    pub metering: Option<pbr::RayMetering>,
    /// Increment on camera cuts, origin rebases or world replacement.
    pub generation: u64,
    pub seed: u32,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            intersection: Intersection::Auto,
            direct: Direct::default(),
            restir_gi: None,
            orca_sharc: None,
            nrc: None,
            nrc_streaming_bounds: None,
            glass_diffuse_reduction: None,
            adaptive_reflection_rate: None,
            adaptive_gi_continuation: None,
            rear_matte_queue_mib: Self::MAX_REAR_MATTE_QUEUE_MIB,
            reflections: Some(Reflections::default()),
            occlusion: Occlusion::default(),
            shadows: Denoiser::default(),
            specular: Denoiser::default(),
            diffuse: Denoiser::default(),
            filters: super::FilterSettings::default(),
            anti_aliasing: AntiAliasing::default(),
            tsr_scale: 1.,
            view: ViewMode::Beauty,
            environment: [0.; 3],
            exposure: 0.,
            display: pbr::RayDisplay::default(),
            metering: None,
            generation: 0,
            seed: 0,
        }
    }
}
impl Denoiser {
    pub(in crate::native::scene3d) const fn requests_nrd(self) -> bool {
        !matches!(self, Self::Off)
    }
}

impl Settings {
    pub const MAX_REAR_MATTE_QUEUE_MIB: u32 = 128;

    pub(super) const fn pixel_gi(self) -> bool {
        self.restir_gi.is_some() || self.orca_sharc.is_some() || self.nrc.is_some()
    }

    /// Exposure and metering affect only the final display. Changing a live
    /// constant sky keeps the same canonical sample domain until it is added
    /// or removed. Camera cuts / world swaps still use generation.
    pub(super) fn shares_history(&self, other: &Self) -> bool {
        (self.environment == [0.; 3]) == (other.environment == [0.; 3])
            && Self {
                environment: other.environment,
                exposure: other.exposure,
                display: other.display,
                metering: other.metering,
                nrc_streaming_bounds: other.nrc_streaming_bounds,
                glass_diffuse_reduction: other.glass_diffuse_reduction,
                adaptive_reflection_rate: other.adaptive_reflection_rate,
                adaptive_gi_continuation: other.adaptive_gi_continuation,
                rear_matte_queue_mib: other.rear_matte_queue_mib,
                ..*self
            } == *other
    }
    pub(super) fn temporal(&self) -> bool {
        self.view == ViewMode::Beauty && self.anti_aliasing != AntiAliasing::Off
    }
    pub(super) fn input_size(&self, size: [u32; 2]) -> [u32; 2] {
        if self.temporal() && self.anti_aliasing == AntiAliasing::Tsr && self.tsr_scale < 1. {
            // Ceil from the lower rounding boundary of the stored f32.
            // For example, 67% is stored slightly above 0.67 and would
            // otherwise request 671 pixels along a 1000-pixel output.
            let ratio = f64::midpoint(
                f64::from(self.tsr_scale.next_down()),
                f64::from(self.tsr_scale),
            );
            size.map(|n| ((f64::from(n) * ratio).ceil() as u32).max(1))
        } else {
            size
        }
    }
    pub(super) fn validate(&self) -> Result<()> {
        if self
            .glass_diffuse_reduction
            .is_some_and(|value| !(0. ..=1.).contains(&value))
        {
            return Err(invalid(
                "glass diffuse reduction must be within zero and one",
            ));
        }
        if self
            .adaptive_reflection_rate
            .is_some_and(|v| !(0.25..=1.).contains(&v))
            || self
                .adaptive_gi_continuation
                .is_some_and(|v| !(0.5..=1.).contains(&v))
        {
            return Err(invalid(
                "adaptive ray quality is outside its supported range",
            ));
        }
        let d = self.direct;
        let a = self.occlusion;
        let positive = |v: f32| v > 0. && v.is_normal();
        let nonnegative = |v: f32| v == 0. || positive(v);
        if self.anti_aliasing == AntiAliasing::SuperResolution(crate::scene3d::SuperResolution::Off)
        {
            return Err(invalid("use AntiAliasing::Off to disable reconstruction"));
        }
        if !(1..=32).contains(&d.candidates)
            || d.neighbors > 16
            || d.history > 64
            || !(0.0..=0.5).contains(&d.angular_radius)
            || !(0.0..=256.).contains(&d.spatial_radius)
            || !nonnegative(a.contact)
            || !positive(a.thickness)
            || !(0.5..=1.0).contains(&self.tsr_scale)
            || !(-20.0..=20.0).contains(&self.exposure)
            || !self.environment.into_iter().all(nonnegative)
            || self.nrc.is_some_and(|gi| {
                self.restir_gi.is_some()
                    || self.orca_sharc.is_some()
                    || !(2..=4).contains(&gi.bounces)
                    || gi.training_frames > 4096
                    || self.nrc_streaming_bounds.is_some_and(|[low, high]| {
                        low.into_iter()
                            .zip(high)
                            .any(|(a, b)| !a.is_finite() || !b.is_finite() || a >= b)
                    })
            })
            || self.orca_sharc.is_some_and(|gi| {
                !(self.restir_gi.is_none()
                    && gi.seed_percent > 0.
                    && gi.seed_percent < 100.
                    && positive(gi.voxel_size)
                    && gi.voxel_size.recip().is_normal()
                    && (1..=4).contains(&gi.bounces))
            })
            || self.restir_gi.is_some_and(|gi| {
                gi.history > 64
                    || gi.neighbors > 8
                    || !(0.0..=256.).contains(&gi.spatial_radius)
                    || !(1..=4).contains(&gi.bounces)
            })
            || self.reflections.is_some_and(|r| {
                r.screen_steps > 256
                    || !positive(r.thickness)
                    || !(0.0..=1.0).contains(&r.max_roughness)
                    || !(0.0..=1.0).contains(&r.min_rate)
                    || r.transmission_layers > 16
            })
            || self.rear_matte_queue_mib > Self::MAX_REAR_MATTE_QUEUE_MIB
        {
            return Err(invalid("invalid hybrid rendering settings"));
        }
        self.filters.validate()?;
        self.display.validate()?;
        if let Some(m) = self.metering {
            m.validate()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hybrid_backend_is_selected_from_device_features() {
        assert_eq!(
            Intersection::Auto.resolve(false).unwrap(),
            Intersection::Software
        );
        assert_eq!(
            Intersection::Auto.resolve(true).unwrap(),
            Intersection::Hardware
        );
        assert_eq!(
            Intersection::Software.resolve(true).unwrap(),
            Intersection::Software
        );
        assert!(Intersection::Hardware.resolve(false).is_err());
    }
    #[test]
    fn hybrid_sun_is_not_counted_twice() {
        let light = |v| {
            Light::new(
                LightKind::Directional {
                    direction: [0., -1., 0.],
                },
                [v; 3],
            )
        };
        let bulb = Light::new(LightKind::Point { position: [1.; 3] }, [2.; 3]);
        let lamps = [light(0.), bulb, light(3.), light(4.)];
        let (key, other) = KeyLight::FirstDirectional.split(&lamps).unwrap();
        assert_eq!(key, Some(light(3.)));
        assert_eq!(other, [light(0.), bulb, light(4.)]);
        assert_eq!(
            KeyLight::None.split(&lamps).unwrap(),
            (None, lamps.to_vec())
        );
        assert!(KeyLight::Directional(1).split(&lamps).is_err());
        assert!(KeyLight::Directional(4).split(&lamps).is_err());
        assert_eq!(
            KeyLight::FirstDirectional.split(&[]).unwrap(),
            (None, vec![])
        );
    }
    #[test]
    fn tsr_preserves_exact_percentages_and_rounds_fractional_pixels_up() {
        let mut settings = Settings {
            anti_aliasing: AntiAliasing::Tsr,
            ..Default::default()
        };
        for percent in 50..=100 {
            settings.tsr_scale = percent as f32 / 100.;
            assert_eq!(settings.input_size([1000, 100]), [10 * percent, percent]);
            assert_eq!(settings.input_size([1, 1]), [1, 1]);
        }
        settings.tsr_scale = 0.707;
        assert_eq!(settings.input_size([160, 128]), [114, 91]);
        settings.tsr_scale = 0.67_f32.next_up();
        assert_eq!(settings.input_size([1000, 100]), [671, 68]);
        settings.view = ViewMode::Motion;
        assert_eq!(settings.input_size([1000, 100]), [1000, 100]);
    }
    #[test]
    fn adaptive_glass_reduction_keeps_history_compatible() {
        let full = Settings::default();
        let mut reduced = full;
        reduced.glass_diffuse_reduction = Some(0.75);
        assert!(full.shares_history(&reduced));
        assert!(reduced.shares_history(&full));
        assert!(reduced.validate().is_ok());
        reduced.glass_diffuse_reduction = Some(f32::NAN);
        assert!(reduced.validate().is_err());
    }

    #[test]
    fn hybrid_settings_reject_invalid_work_before_allocating() {
        let mut s = Settings::default();
        s.validate().unwrap();
        s.direct.candidates = 0;
        assert!(s.validate().is_err());
        s.direct.candidates = 1;
        s.restir_gi = Some(RestirGi::default());
        s.orca_sharc = Some(OrcaSharc::default());
        assert!(s.validate().is_err());
        s.orca_sharc = None;
        s.validate().unwrap();
        s.occlusion.thickness = f32::NAN;
        assert!(s.validate().is_err());
    }

    #[test]
    fn hybrid_matte_queue_limit_changes_scheduling_without_invalidating_history() {
        let normal = Settings::default();
        assert_eq!(normal.rear_matte_queue_mib, 128);
        for rear_matte_queue_mib in [0, 1, 64, 128] {
            let adjusted = Settings {
                rear_matte_queue_mib,
                ..normal
            };
            assert!(adjusted.validate().is_ok());
            assert!(normal.shares_history(&adjusted));
        }
        let invalid = Settings {
            rear_matte_queue_mib: 129,
            ..normal
        };
        assert!(invalid.validate().is_err());
    }
}
