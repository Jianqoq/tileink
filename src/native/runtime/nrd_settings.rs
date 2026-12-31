//! Public controls of Tileink's three optional NRD signals. Each signal has
//! its own settings and history. Distances use the renderer's world units.
//! The bridge consumes the same immutable snapshot as the input shaders.

/// Classes stored in the two material bits of the normal guide. Selection
/// is opt-in. A class does not imply that any particular object is moving.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[repr(u32)]
pub enum SurfaceClass {
    Opaque,
    Metallic,
    Transmitting,
    Thin,
    #[default]
    Unassigned,
}

/// Which surface classes to keep separate when sampling neighbors.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[repr(u32)]
pub enum MaterialSeparation {
    All,
    TransmissionAndThin,
    ThinOnly,
    #[default]
    None,
}

/// How to fill skipped reflection samples before accumulation.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[repr(u32)]
pub enum HitReconstruction {
    /// Legacy name for disabling NRD hit reconstruction and tracing every pixel.
    Spatial,
    #[default]
    Area3x3,
    Area5x5,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct NrdSettings {
    pub common: NrdCommon,
    pub sigma: Sigma,
    /// Legacy bridge fields. Hybrid diffuse uses `reblur`.
    pub relax: Relax,
    pub reblur: Reblur,
}

impl NrdSettings {
    pub(crate) fn valid(&self) -> bool {
        self.common.valid() && self.sigma.valid() && self.relax.valid() && self.reblur.valid()
    }

    pub(crate) fn needs_classes(&self) -> bool {
        self.common.attached_class != SurfaceClass::Unassigned
            || self.common.strand_class != SurfaceClass::Unassigned
            || self.common.alternate_class != SurfaceClass::Unassigned
            || self.reblur.material_floor != MaterialSeparation::None
    }
}

// Tileink NRD bridge, version 5. The two final REBLUR flags share a word.
const _: () = {
    assert!(std::mem::size_of::<NrdSettings>() == 240);
    assert!(std::mem::offset_of!(NrdSettings, sigma) == 36);
    assert!(std::mem::offset_of!(NrdSettings, relax) == 44);
    assert!(std::mem::offset_of!(NrdSettings, reblur) == 128);
    assert!(std::mem::offset_of!(Reblur, motion_only) == 109);
};

/// NRD · Shared controls.
#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(C)]
pub struct NrdCommon {
    /// Keep the unfiltered signal beyond this view depth in world units. Range: 1–65000.
    pub range: f32,
    /// Relative depth tolerance for reuse. Lower values reject old samples more often. Range: 0.01–0.02.
    pub disocclusion: f32,
    /// Second depth tolerance for the selected strand class. Thickness controls the blend. Range: 0.02–0.2.
    pub alternate_disocclusion: f32,
    /// Width in millionths of a world unit for the selected strand class. Range: 0.000001–0.01.
    pub strand_thickness: f32,
    /// Milliseconds per frame. Zero lets NRD estimate the interval. Fix it for repeatable offline captures. Range: 0–250.
    pub frame_time_ms: f32,
    /// Show the input on the left. Zero applies NRD across the image. Range: 0–1.
    pub split_screen: f32,
    /// Use strand treatment only for the selected surface class. Unassigned by default.
    pub strand_class: SurfaceClass,
    /// Select only when all surfaces of that class move with the camera. Also affects their reflections.
    pub attached_class: SurfaceClass,
    /// Select a surface class for the alternate history repair stride.
    pub alternate_class: SurfaceClass,
}

impl Default for NrdCommon {
    fn default() -> Self {
        Self {
            range: 65000.0,
            disocclusion: 0.01,
            alternate_disocclusion: 0.05,
            strand_thickness: 0.00008,
            frame_time_ms: 0.0,
            split_screen: 0.0,
            strand_class: SurfaceClass::default(),
            attached_class: SurfaceClass::default(),
            alternate_class: SurfaceClass::default(),
        }
    }
}

impl NrdCommon {
    fn valid(self) -> bool {
        (1.0..=65000.0).contains(&self.range)
            && (0.01..=0.02).contains(&self.disocclusion)
            && (0.02..=0.2).contains(&self.alternate_disocclusion)
            && (1.0e-6..=0.01).contains(&self.strand_thickness)
            && (0.0..=250.0).contains(&self.frame_time_ms)
            && (0.0..=1.0).contains(&self.split_screen)
    }
}

/// SIGMA · Shadows controls.
#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(C)]
pub struct Sigma {
    /// Relative distance allowed from the shadow receiver plane. Range: 0.0001–1.
    pub plane_sensitivity: f32,
    /// Number of frames to stabilize soft shadows. Zero disables temporal stabilization. Range: 0–7.
    pub stabilization_frames: u32,
}

impl Default for Sigma {
    fn default() -> Self {
        Self {
            plane_sensitivity: 0.02,
            stabilization_frames: 5,
        }
    }
}

impl Sigma {
    fn valid(self) -> bool {
        (0.0001..=1.0).contains(&self.plane_sensitivity) && self.stabilization_frames <= 7
    }
}

/// RELAX · Direct diffuse controls.
#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(C)]
pub struct Relax {
    /// Maximum diffuse history. Longer histories stabilize noise but respond more slowly to lighting changes. Range: 0–255.
    pub history_frames: u32,
    /// Short history used to detect changes. Equal to diffuse history disables it. Range: 0–255.
    pub fast_frames: u32,
    /// Frames to reconstruct newly exposed surfaces. Kept shorter than fast history. Range: 0–3.
    pub repair_frames: u32,
    /// Distance in pixels between taps while history is short. Range: 1–64.
    pub repair_stride: u32,
    /// Pixel spacing for the alternate class selected under NRD. Range: 1–64.
    pub alternate_stride: u32,
    /// Larger powers reject more samples with different normals during repair. Range: 0.1–64.
    pub normal_power: f32,
    /// Clamp long history relative to fast history. Smaller values tighten the clamp. Range: 1–3.
    pub clamp_sigma: f32,
    /// Spatial radius in pixels before accumulation. Zero skips the prepass. Range: 0–128.
    pub prepass_radius: f32,
    /// Raise the floor to let samples with different hit distances contribute more. Range: 0.001–0.2.
    pub min_hit_weight: f32,
    /// Use spatial variance estimation below this history length. Range: 0–255.
    pub variance_frames: u32,
    /// Control how much brightness variation the wavelet filter accepts. Range: 0.01–16.
    pub luminance_scale: f32,
    /// Set normal tolerance as a fraction of the diffuse lobe. Range: 0.01–1.
    pub lobe_fraction: f32,
    /// More à-trous passes cover a wider neighborhood and require more work. Range: 2–8.
    pub iterations: u32,
    /// Set a lower bound on neighbor weights across a brightness change. Range: 0–1.
    pub min_luminance_weight: f32,
    /// Lower values reduce blending across depth edges. Range: 0.0001–1.
    pub depth_threshold: f32,
    /// Favor the current signal after history exceeds its clamp. Range: 0–1.
    pub acceleration: f32,
    /// Scale the local variance used to detect a lighting change. Range: 0.01–16.
    pub spatial_sigma: f32,
    /// Scale temporal variance when detecting lighting changes. Range: 0.01–16.
    pub temporal_sigma: f32,
    /// Fraction of history to drop on abrupt lighting changes. Zero retains it. Range: 0–1.
    pub reset_amount: f32,
    /// Limit mixing across selected material classes.
    pub material_floor: MaterialSeparation,
    /// Reduce isolated outliers. Tiny genuine highlights may also dim.
    pub anti_firefly: bool,
}

impl Default for Relax {
    fn default() -> Self {
        Self {
            history_frames: 30,
            fast_frames: 6,
            repair_frames: 3,
            repair_stride: 14,
            alternate_stride: 14,
            normal_power: 8.0,
            clamp_sigma: 2.0,
            prepass_radius: 30.0,
            min_hit_weight: 0.1,
            variance_frames: 3,
            luminance_scale: 2.0,
            lobe_fraction: 0.5,
            iterations: 5,
            min_luminance_weight: 0.0,
            depth_threshold: 0.003,
            acceleration: 0.3,
            spatial_sigma: 4.5,
            temporal_sigma: 0.5,
            reset_amount: 0.5,
            material_floor: MaterialSeparation::default(),
            anti_firefly: true,
        }
    }
}

impl Relax {
    fn valid(self) -> bool {
        self.history_frames <= 255
            && self.fast_frames <= 255
            && self.repair_frames <= 3
            && (1..=64).contains(&self.repair_stride)
            && (1..=64).contains(&self.alternate_stride)
            && (0.1..=64.0).contains(&self.normal_power)
            && (1.0..=3.0).contains(&self.clamp_sigma)
            && (0.0..=128.0).contains(&self.prepass_radius)
            && (0.001..=0.2).contains(&self.min_hit_weight)
            && self.variance_frames <= 255
            && (0.01..=16.0).contains(&self.luminance_scale)
            && (0.01..=1.0).contains(&self.lobe_fraction)
            && (2..=8).contains(&self.iterations)
            && (0.0..=1.0).contains(&self.min_luminance_weight)
            && (0.0001..=1.0).contains(&self.depth_threshold)
            && (0.0..=1.0).contains(&self.acceleration)
            && (0.01..=16.0).contains(&self.spatial_sigma)
            && (0.01..=16.0).contains(&self.temporal_sigma)
            && (0.0..=1.0).contains(&self.reset_amount)
            && self.fast_frames <= self.history_frames
            && self.repair_frames <= self.fast_frames.saturating_sub(1)
    }
}

/// REBLUR · Reflections controls.
#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(C)]
pub struct Reblur {
    /// Base distance in world units for normalizing specular hit distances. Range: 0.01–64.
    pub distance_base: f32,
    /// Expand the normalization range with view depth. Range: 0.001–4.
    pub distance_depth: f32,
    /// Expand the range for smooth surfaces to retain distant reflection distances. Range: 1–128.
    pub distance_gloss: f32,
    /// Increase the tolerance for fluctuations to avoid resets caused by noise. Range: 0.01–16.
    pub lag_sigma: f32,
    /// Smaller values respond more quickly to real lighting changes. Range: 0.01–16.
    pub lag_sensitivity: f32,
    /// Shorten history on surfaces smoother than this threshold. Zero disables it. Range: 0–1.
    pub responsive_roughness: f32,
    /// Minimum history on smooth surfaces when responsive accumulation is enabled. Range: 0–62.
    pub responsive_frames: u32,
    /// Control how quickly the blur radius shrinks as history builds. Range: 0.01–16.
    pub convergence_scale: f32,
    /// Adjust filtering early in convergence on newly visible surfaces. Range: 0–1.
    pub convergence_bias: f32,
    /// Share of the history length affected by the short-history bias. Range: 0.01–1.
    pub convergence_fraction: f32,
    /// Maximum number of frames of specular accumulation. Zero disables accumulation. Range: 0–63.
    pub history_frames: u32,
    /// Short history for changes. Equal to specular history disables it. Range: 0–63.
    pub fast_frames: u32,
    /// Frames for the last stabilization pass, capped by specular history. Zero disables it. Range: 0–63.
    pub stabilization_frames: u32,
    /// Length of history to repair after failed reprojection. Kept shorter than fast history. Range: 0–62.
    pub repair_frames: u32,
    /// Spacing between repair samples in pixels while history is short. Range: 1–64.
    pub repair_stride: u32,
    /// Pixel spacing for the alternate class selected under NRD. Range: 1–64.
    pub alternate_stride: u32,
    /// Clamp the long history relative to the fast history. Range: 1–3.
    pub clamp_sigma: f32,
    /// Spatial radius before accumulation in pixels. Zero skips the prepass. Range: 0–128.
    pub prepass_radius: f32,
    /// Lower the weight floor to better separate different reflection distances. Range: 0.001–0.2.
    pub min_hit_weight: f32,
    /// Minimum spatial radius in pixels after convergence. Range: 0–128.
    pub min_radius: f32,
    /// Maximum spatial radius in pixels before convergence. Range: 0–128.
    pub max_radius: f32,
    /// Limit differences in surface normals relative to specular lobe width. Range: 0.01–1.
    pub lobe_fraction: f32,
    /// Tolerance for roughness differences relative to the center pixel. Range: 0.01–1.
    pub roughness_fraction: f32,
    /// Lower values reduce blending across geometric edges. Range: 0.0001–1.
    pub plane_sensitivity: f32,
    /// Lower values suppress isolated outliers more strongly but may dim highlights. Range: 1–3.
    pub outlier_scale: f32,
    /// Limit mixing across selected surface classes.
    pub material_floor: MaterialSeparation,
    /// Choose NRD hit distance reconstruction. When disabled, every eligible pixel is traced.
    pub reconstruction: HitReconstruction,
    /// Suppress isolated bright samples in reflections. Tiny highlights may dim.
    pub anti_firefly: bool,
    /// Keep the original specular color and use the prepass only to estimate specular motion.
    pub motion_only: bool,
}

impl Default for Reblur {
    fn default() -> Self {
        Self {
            distance_base: 3.0,
            distance_depth: 0.1,
            distance_gloss: 20.0,
            lag_sigma: 2.0,
            lag_sensitivity: 3.0,
            responsive_roughness: 0.0,
            responsive_frames: 3,
            convergence_scale: 1.0,
            convergence_bias: 0.2,
            convergence_fraction: 0.8,
            history_frames: 30,
            fast_frames: 6,
            stabilization_frames: 30,
            repair_frames: 3,
            repair_stride: 14,
            alternate_stride: 14,
            clamp_sigma: 2.0,
            prepass_radius: 50.0,
            min_hit_weight: 0.1,
            min_radius: 1.0,
            max_radius: 30.0,
            lobe_fraction: 0.15,
            roughness_fraction: 0.15,
            plane_sensitivity: 0.02,
            outlier_scale: 2.0,
            material_floor: MaterialSeparation::default(),
            reconstruction: HitReconstruction::default(),
            anti_firefly: true,
            motion_only: false,
        }
    }
}

impl Reblur {
    fn valid(self) -> bool {
        (0.01..=64.0).contains(&self.distance_base)
            && (0.001..=4.0).contains(&self.distance_depth)
            && (1.0..=128.0).contains(&self.distance_gloss)
            && (0.01..=16.0).contains(&self.lag_sigma)
            && (0.01..=16.0).contains(&self.lag_sensitivity)
            && (0.0..=1.0).contains(&self.responsive_roughness)
            && self.responsive_frames <= 62
            && (0.01..=16.0).contains(&self.convergence_scale)
            && (0.0..=1.0).contains(&self.convergence_bias)
            && (0.01..=1.0).contains(&self.convergence_fraction)
            && self.history_frames <= 63
            && self.fast_frames <= 63
            && self.stabilization_frames <= 63
            && self.repair_frames <= 62
            && (1..=64).contains(&self.repair_stride)
            && (1..=64).contains(&self.alternate_stride)
            && (1.0..=3.0).contains(&self.clamp_sigma)
            && (0.0..=128.0).contains(&self.prepass_radius)
            && (0.001..=0.2).contains(&self.min_hit_weight)
            && (0.0..=128.0).contains(&self.min_radius)
            && (0.0..=128.0).contains(&self.max_radius)
            && (0.01..=1.0).contains(&self.lobe_fraction)
            && (0.01..=1.0).contains(&self.roughness_fraction)
            && (0.0001..=1.0).contains(&self.plane_sensitivity)
            && (1.0..=3.0).contains(&self.outlier_scale)
            && self.fast_frames <= self.history_frames
            && self.repair_frames <= self.fast_frames.saturating_sub(1)
            && self.stabilization_frames <= self.history_frames
            && self.responsive_frames <= self.repair_frames
            && self.min_radius <= self.max_radius
    }
}
