use tileink::scene3d::pbr::Atmosphere;
use tileink::scene3d::pbr::Ocean;
pub use tileink::scene3d::pbr::trace::RayPreset;
use tileink::scene3d::{
    DebugView, Msaa,
    pbr::{Effects, FogQuality},
};
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(remote = "RayPreset")]
pub enum SavedPreset {
    Auto,
    D,
    E,
    F,
}

pub use tileink::scene3d::SuperResolution;
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(remote = "SuperResolution")]
pub enum SavedResolution {
    Off,
    Quality,
    Balanced,
    Performance,
    Dlaa,
    FsrNative,
    FsrQuality,
    FsrBalanced,
    FsrPerformance,
}

/// Available to a game's graphics settings menu after its first presentation.
#[derive(bevy_ecs::prelude::Resource, Default, Copy, Clone, PartialEq, Eq, Debug)]
pub struct ReconstructionSupport {
    pub nrd: bool,
    pub fsr: bool,
    pub dlaa: bool,
    pub dlss_sr: bool,
    pub dlss_rr: bool,
}
impl ReconstructionSupport {
    pub fn supports(self, mode: SuperResolution, rr: bool) -> bool {
        if mode.fsr() {
            self.fsr && !rr
        } else if mode == SuperResolution::Dlaa {
            self.dlaa && !rr
        } else {
            mode == SuperResolution::Off || self.dlss_sr
        }
    }
    pub fn query(ctx: &tileink::NativeContext) -> Self {
        Self {
            nrd: ctx.supports_nrd(),
            fsr: ctx.supports_fsr(),
            dlaa: ctx.supports_dlaa(),
            dlss_sr: ctx.supports_dlss_super_resolution(),
            dlss_rr: ctx.supports_dlss_ray_reconstruction(),
        }
    }
}
/// View-local reconstruction controls.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Sampling {
    pub specular: bool,
    pub curve_width: f32,
    pub target_fps: u32,
}
impl Default for Sampling {
    fn default() -> Self {
        Self {
            specular: true,
            curve_width: 0.75,
            target_fps: 60,
        }
    }
}
impl Sampling {
    pub fn valid(self) -> bool {
        (0.0..=2.).contains(&self.curve_width) && (15..=240).contains(&self.target_fps)
    }
}
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(remote = "Ocean")]
pub struct SavedOcean {
    enabled: bool,
    level: f32,
    time: f32,
    wind_speed: f32,
    direction: f32,
    fetch: f32,
    choppiness: f32,
    absorption: [f32; 3],
    #[serde(skip)]
    wakes: [tileink::scene3d::pbr::Wake; 4],
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(remote = "Atmosphere")]
pub struct SavedAtmosphere {
    haze: f32,
    ground: [f32; 3],
}

fn default_elevation() -> f32 {
    0.88_f32.atan()
}

/// Denoising is independent of shadow visibility and viewport scaling.
/// Preserve the preference when opening the same scene on a different GPU.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Denoiser {
    Off,
    #[default]
    Nrd,
    Reconstruction,
}
impl Denoiser {
    pub fn available(self, s: ReconstructionSupport) -> bool {
        match self {
            Self::Off => true,
            Self::Nrd => s.nrd,
            Self::Reconstruction => s.dlss_rr,
        }
    }
    pub fn resolve(self, s: ReconstructionSupport) -> Self {
        if self.available(s) {
            self
        } else if s.nrd {
            Self::Nrd
        } else if s.dlss_rr {
            Self::Reconstruction
        } else {
            Self::Off
        }
    }
    pub fn choices(s: ReconstructionSupport) -> impl Iterator<Item = Self> {
        [Self::Off, Self::Nrd, Self::Reconstruction]
            .into_iter()
            .filter(move |m| m.available(s))
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Nrd => "NRD",
            Self::Reconstruction => "DLSS RR",
        }
    }
}
fn read_denoiser<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Denoiser, D::Error> {
    #[derive(serde::Deserialize)]
    #[serde(untagged)]
    enum Saved {
        Choice(Denoiser),
        Legacy(bool),
    }
    Ok(match <Saved as serde::Deserialize>::deserialize(d)? {
        Saved::Choice(m) => m,
        Saved::Legacy(true) => Denoiser::Reconstruction,
        Saved::Legacy(false) => Denoiser::Nrd,
    })
}
impl Settings {
    pub fn active_denoiser(&self, s: ReconstructionSupport) -> Denoiser {
        if self.lighting == LightingMode::Path
            || self.ray_shadows
            || self.ray_reflections
            || self.ray_gi
        {
            self.denoiser.resolve(s)
        } else {
            Denoiser::Off
        }
    }
}
/// Real-time lighting paths. Reconstruction and hardware traversal are
/// independent capabilities, neither enables a shadow-map fallback.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum LightingMode {
    #[default]
    Hybrid,
    Path,
}
const fn sun_radius() -> f32 {
    0.00465
}
const fn enabled() -> bool {
    true
}

// Keep the native renderer independent of Bevy document serialization.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(remote = "FogQuality")]
pub enum SavedFogQuality {
    Low,
    Medium,
    High,
    Ultra,
}
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(remote = "Effects")]
pub struct SavedEffects {
    gtao: f32,
    reflections: f32,
    bloom: f32,
    aperture: f32,
    focus: f32,
    shutter: f32,
    fog: f32,
    #[serde(default, with = "SavedFogQuality")]
    fog_quality: FogQuality,
    #[serde(default)]
    volume_range: f32,
    #[serde(default)]
    fog_spheres: [[f32; 4]; 4],
    #[serde(default)]
    fog_density: [f32; 4],
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Filter {
    Auto,
    Performance,
    Quality,
    Off,
    // Read old projects once. Saving always writes the current selection.
    #[serde(
        alias = "Taa",
        alias = "Tsr",
        alias = "Tsr2",
        alias = "Smaa",
        alias = "Fxaa"
    )]
    Fsr,
    Dlaa,
    Msaa2,
    #[serde(alias = "Hybrid")]
    Msaa4,
    Msaa8,
    #[serde(alias = "TaaSsaa2")]
    Ssaa2,
    Ssaa4,
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn zero_effects_are_the_document_default_and_each_strength_round_trips() {
        let mut value = serde_json::to_value(Settings::default()).unwrap();
        value.as_object_mut().unwrap().remove("effects");
        let mut s: Settings = serde_json::from_value(value).unwrap();
        assert_eq!(s.effects, Effects::default());
        s.effects = Effects {
            gtao: 0.4,
            reflections: 0.7,
            bloom: 1.5,
            aperture: 4.,
            focus: 7.,
            shutter: 0.25,
            fog: 0.03,
            fog_quality: FogQuality::Ultra,
            volume_range: 180.,
            fog_spheres: [[0., 1., 2., 12.]; 4],
            fog_density: [0.03, 0., 0., 0.],
        };
        let encoded = serde_json::to_value(s).unwrap();
        let mut legacy = encoded.clone();
        legacy["effects"]
            .as_object_mut()
            .unwrap()
            .remove("fog_quality");
        let old = serde_json::from_value::<Settings>(legacy).unwrap();
        assert_eq!(old.effects.fog_quality, FogQuality::High);
        assert_eq!(old.effects.fog, s.effects.fog);
        assert_eq!(serde_json::from_value::<Settings>(encoded).unwrap(), s);
    }
    #[test]
    fn portable_settings_preserve_requested_aa_and_render_support() {
        let mut support = ReconstructionSupport::default();
        assert_eq!(Filter::Quality.on_device(support, |_| true), Filter::Msaa4);
        assert_eq!(Filter::Fsr.on_device(support, |_| false), Filter::Off);
        support.fsr = true;
        assert_eq!(Filter::Dlaa.on_device(support, |_| true), Filter::Fsr);
        assert!(!support.supports(SuperResolution::FsrQuality, true));
        assert_eq!(
            serde_json::from_str::<Filter>(r#""Taa""#).unwrap(),
            Filter::Fsr
        );
        for f in Filter::ALL {
            assert_eq!(
                serde_json::from_value::<Filter>(serde_json::to_value(f).unwrap()).unwrap(),
                f
            );
        }
    }
}
impl Filter {
    pub const ALL: [Self; 8] = [
        Self::Off,
        Self::Fsr,
        Self::Dlaa,
        Self::Msaa2,
        Self::Msaa4,
        Self::Msaa8,
        Self::Ssaa2,
        Self::Ssaa4,
    ];
    pub fn temporal(self) -> bool {
        matches!(self, Self::Auto | Self::Quality | Self::Fsr | Self::Dlaa)
    }
    pub fn available(self, s: ReconstructionSupport) -> bool {
        match self {
            Self::Fsr => s.fsr,
            Self::Dlaa => s.dlaa,
            _ => true,
        }
    }
    pub fn native(self) -> SuperResolution {
        match self {
            Self::Fsr => SuperResolution::FsrNative,
            Self::Dlaa => SuperResolution::Dlaa,
            _ => SuperResolution::Off,
        }
    }
    pub fn supersampling(self) -> tileink::scene3d::Supersampling {
        use tileink::scene3d::Supersampling;
        match self {
            Self::Ssaa2 => Supersampling::Two,
            Self::Ssaa4 => Supersampling::Four,
            _ => Supersampling::Off,
        }
    }
    /// Resolve per device without silently changing the saved preference.
    pub(crate) fn on_device(
        self,
        s: ReconstructionSupport,
        supports: impl Fn(Msaa) -> bool,
    ) -> Self {
        let mode = match self {
            Self::Quality | Self::Auto => Self::Fsr,
            Self::Performance => Self::Off,
            _ => self,
        };
        if !mode.available(s) {
            if s.fsr {
                Self::Fsr
            } else if s.dlaa {
                Self::Dlaa
            } else if supports(Msaa::X4) {
                Self::Msaa4
            } else if supports(Msaa::X2) {
                Self::Msaa2
            } else {
                Self::Off
            }
        } else if mode.coverage() != Msaa::Off && !supports(mode.coverage()) {
            Self::Off
        } else {
            mode
        }
    }
    pub fn coverage(self) -> Msaa {
        match self {
            Self::Msaa2 => Msaa::X2,
            Self::Msaa4 => Msaa::X4,
            Self::Msaa8 => Msaa::X8,
            _ => Msaa::Off,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Fsr => "FSR Native AA",
            Self::Dlaa => "DLSS DLAA",
            Self::Msaa2 => "MSAA 2x",
            Self::Msaa4 => "MSAA 4x",
            Self::Msaa8 => "MSAA 8x",
            Self::Auto => "Auto",
            Self::Performance => "Performance",
            Self::Quality => "Quality",
            Self::Ssaa2 => "SSAA 2×2",
            Self::Ssaa4 => "SSAA 4×4",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Settings {
    pub filter: Filter,
    #[serde(default)]
    pub sampling: Sampling,
    pub exposure: f32,
    pub environment: f32,
    pub direction: f32,
    #[serde(default = "default_elevation")]
    pub elevation: f32,
    #[serde(default)]
    pub sky: bool,
    #[serde(default)]
    pub weather: Weather,
    /// Scheduling only. Measure with the target GPU and scene before opting in.
    #[serde(default)]
    pub async_sky: bool,
    #[serde(default, with = "SavedAtmosphere")]
    pub atmosphere: Atmosphere,
    #[serde(default, with = "SavedOcean")]
    pub ocean: Ocean,
    #[serde(default)]
    pub planar_reflections: bool,
    pub intensity: f32,
    #[serde(default)]
    pub lighting: LightingMode,
    #[serde(default = "sun_radius")]
    pub sun_radius: f32,
    #[serde(default = "enabled")]
    pub ray_shadows: bool,
    #[serde(default)]
    pub ray_reflections: bool,
    #[serde(default)]
    pub ray_gi: bool,
    #[serde(default, alias = "dlss_rr", deserialize_with = "read_denoiser")]
    pub denoiser: Denoiser,
    #[serde(default, with = "SavedPreset")]
    pub rr_model: RayPreset,
    #[serde(default, alias = "dlss_sr", with = "SavedResolution")]
    pub upscale: SuperResolution,
    pub fill: f32,
    pub scale: f32,
    #[serde(skip)]
    pub debug: DebugView,
    pub lod: f32,
    pub contact: f32,
    #[serde(default, with = "SavedEffects")]
    pub effects: Effects,
}
impl Settings {
    /// Resolve from the simulation clock, never wall time. Pausing freezes
    /// the sun and the cloud field in both views and in static captures.
    pub fn weather_at(
        self,
        seconds: f32,
    ) -> Result<(Self, tileink::scene3d::pbr::CloudLayer), tileink::NativeError> {
        let mut out = self;
        let w = self.weather;
        if !seconds.is_finite()
            || !(0.0..=24.).contains(&w.hour)
            || !(0.0..=864000.).contains(&w.day_seconds)
            || !(0.0..=1.).contains(&w.coverage)
            || !(0.0..=1.).contains(&w.fog)
            || w.wind.iter().any(|v| !(-200.0..=200.).contains(v))
            || !(0.0..=1.).contains(&w.night_light)
        {
            return Err(tileink::NativeError::Recording(
                "invalid weather parameters".into(),
            ));
        }
        if w.day_seconds > 0. {
            let phase = (w.hour / 24. + seconds.rem_euclid(w.day_seconds) / w.day_seconds)
                * std::f32::consts::TAU;
            // Fixed latitude. East at dawn, west at dusk. A faint
            // opposite light below the horizon supplies the moonlit phase.
            let sun = glam::vec3(phase.sin(), -phase.cos() * 0.8660254, phase.cos() * 0.5);
            let daylight = sun.y >= 0.;
            let source = if daylight { sun } else { -sun };
            out.elevation = source.y.asin();
            out.direction = source.x.atan2(source.z);
            if !daylight {
                out.intensity *= w.night_light;
            }
            out.sky = true;
        }
        out.effects.fog = out.effects.fog.max(w.fog);
        if w.coverage > 0. {
            out.sky = true;
        }
        let drift = if w.coverage == 0. {
            [0.; 2]
        } else {
            w.wind.map(|v| v * seconds * 0.001)
        };
        Ok((
            out,
            tileink::scene3d::pbr::CloudLayer {
                coverage: w.coverage,
                drift,
                ..Default::default()
            },
        ))
    }

    /// Incoming solar direction shared by surface lighting and ray traversal.
    pub fn sunlight(&self) -> glam::Vec3 {
        let (s, c) = self.direction.sin_cos();
        let (y, r) = self.elevation.sin_cos();
        glam::vec3(r * s, y, r * c)
    }
    /// Give live views and static captures the same light order and budget.
    pub fn additional_lights(
        &self,
        bounds: (glam::Vec3, f32),
        fixed: &[tileink::scene3d::pbr::Light],
        extracted: &[tileink::scene3d::pbr::Light],
    ) -> Vec<tileink::scene3d::pbr::Light> {
        use glam::Vec3;
        use tileink::scene3d::pbr;
        let mut lights = fixed.to_vec();
        if self.fill > 0. {
            let center = bounds.0;
            let r = bounds.1;
            lights.push(pbr::Light::Point {
                position: center + Vec3::new(-1.6, 0.7, 1.) * r,
                intensity: Vec3::new(0.55, 0.7, 1.) * self.fill * r * r,
                range: 5. * r,
            });
            lights.push(pbr::Light::Directional {
                toward: Vec3::new(1., 0.5, -1.),
                irradiance: Vec3::new(1., 0.75, 0.5) * self.fill * 0.5,
            });
        }
        lights.extend(
            extracted
                .iter()
                .copied()
                .take(16usize.saturating_sub(lights.len())),
        );
        lights.truncate(16);
        lights
    }
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            filter: Filter::Fsr,
            sampling: Sampling::default(),
            exposure: 1.0,
            environment: 0.75,
            direction: -0.65,
            elevation: default_elevation(),
            sky: false,
            weather: Weather::default(),
            async_sky: false,
            atmosphere: Atmosphere::default(),
            ocean: Ocean::default(),
            planar_reflections: false,
            intensity: 4.,
            lighting: LightingMode::Hybrid,
            sun_radius: sun_radius(),
            ray_shadows: true,
            ray_reflections: false,
            ray_gi: false,
            denoiser: Denoiser::Nrd,
            rr_model: RayPreset::Auto,
            upscale: SuperResolution::Off,
            fill: 0.,
            scale: 1.,
            debug: DebugView::Lit,
            lod: 0.,
            contact: 0.08,
            effects: Effects::default(),
        }
    }
}
/// Weather is opt-in. Zero day length preserves the manually authored sun.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Weather {
    pub hour: f32,
    pub day_seconds: f32,
    pub coverage: f32,
    /// Horizontal wind velocity in metres per second.
    pub wind: [f32; 2],
    pub fog: f32,
    pub night_light: f32,
}
impl Default for Weather {
    fn default() -> Self {
        Self {
            hour: 12.,
            day_seconds: 0.,
            coverage: 0.,
            wind: [8., 0.],
            fog: 0.,
            night_light: 0.035,
        }
    }
}
#[test]
fn simulated_weather_wraps_without_changing_authored_lighting() {
    let mut cfg = Settings::default();
    assert_eq!(cfg.weather_at(120.).unwrap().0, cfg);
    assert!(!cfg.async_sky);
    cfg.async_sky = true;
    assert!(
        serde_json::from_value::<Settings>(serde_json::to_value(cfg).unwrap())
            .unwrap()
            .async_sky
    );
    cfg.weather = Weather {
        day_seconds: 120.,
        coverage: 0.6,
        fog: 0.002,
        ..Default::default()
    };
    let (day, clouds) = cfg.weather_at(0.).unwrap();
    let (night, wind) = cfg.weather_at(60.).unwrap();
    assert_eq!(day, cfg.weather_at(120.).unwrap().0);
    assert!(night.intensity < day.intensity);
    assert!(day.sky && day.effects.fog >= 0.002);
    assert_ne!(clouds.drift, wind.drift);
    assert!(cfg.weather_at(f32::NAN).is_err());
    cfg.weather.coverage = 2.;
    assert!(cfg.weather_at(0.).is_err());
}

#[test]
fn legacy_preferences_migrate_and_explicit_off_survives_device_changes() {
    let both = ReconstructionSupport {
        nrd: true,
        dlss_rr: true,
        ..Default::default()
    };
    let mut cfg = Settings {
        lighting: LightingMode::Path,
        ray_shadows: false,
        ray_reflections: false,
        ray_gi: false,
        ..Default::default()
    };
    for value in Denoiser::choices(both) {
        cfg.denoiser = value;
        let mut json = serde_json::to_value(cfg).unwrap();
        let restored: Settings = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(restored.active_denoiser(both), value);
        assert_eq!(
            restored.active_denoiser(ReconstructionSupport::default()),
            Denoiser::Off
        );
        json.as_object_mut().unwrap().remove("denoiser");
        json["dlss_rr"] = serde_json::json!(true);
        assert_eq!(
            serde_json::from_value::<Settings>(json).unwrap().denoiser,
            Denoiser::Reconstruction
        );
    }
    cfg.lighting = LightingMode::Hybrid;
    assert_eq!(cfg.active_denoiser(both), Denoiser::Off);
}
