use tileink::scene3d::pbr::Atmosphere;
use tileink::scene3d::pbr::Ocean;
use tileink::scene3d::pbr::ShadowSettings;
pub use tileink::scene3d::pbr::trace::RayPreset;
use tileink::scene3d::{DebugView, Msaa, pbr::Effects};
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
}

/// Available to a game's graphics settings menu after its first presentation.
#[derive(bevy_ecs::prelude::Resource, Default, Copy, Clone, PartialEq, Eq, Debug)]
pub struct ReconstructionSupport {
    pub nrd: bool,
    pub dlss_sr: bool,
    pub dlss_rr: bool,
}
impl ReconstructionSupport {
    pub fn query(ctx: &tileink::NativeContext) -> Self {
        Self {
            nrd: ctx.supports_nrd(),
            dlss_sr: ctx.supports_dlss_super_resolution(),
            dlss_rr: ctx.supports_dlss_ray_reconstruction(),
        }
    }
}
/// View-local reconstruction controls. Manual TAA is independent of MSAA.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Sampling {
    pub thin_geometry: bool,
    pub specular: bool,
    pub curve_width: f32,
    pub target_fps: u32,
}
impl Default for Sampling {
    fn default() -> Self {
        Self {
            thin_geometry: true,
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

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(remote = "ShadowSettings")]
pub struct SavedShadows {
    resolution: u32,
    atlas_limit: u32,
    transition: f32,
    angular_radius: f32,
    contact_length: f32,
    #[serde(default)]
    virtual_pages: bool,
    #[serde(skip)]
    show_splits: bool,
}

// Keep the native renderer independent of Bevy document serialization.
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
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Filter {
    Auto,
    Performance,
    Quality,
    Off,
    Fxaa,
    Smaa,
    Msaa2,
    Msaa4,
    Msaa8,
    Taa,
    Hybrid,
    Ssaa2,
    Ssaa4,
    /// Accumulate four times as many pixels before the linear-light resolve.
    /// A one-pixel stem can then retain distinct samples from its background.
    TaaSsaa2,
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
        };
        let encoded = serde_json::to_value(s).unwrap();
        assert_eq!(serde_json::from_value::<Settings>(encoded).unwrap(), s);
    }
    #[test]
    fn portable_settings_preserve_requested_aa_and_render_supported_frames() {
        assert_eq!(Filter::Quality.on_device(|_| true).coverage(), Msaa::X4);
        assert_eq!(Filter::Quality.on_device(|_| false), Filter::Taa);
        assert_eq!(Filter::Performance.on_device(|_| false), Filter::Fxaa);
        for f in Filter::ALL {
            assert_eq!(f.on_device(|_| true), f);
            let fallback = f.on_device(|_| false);
            assert_eq!(
                fallback,
                if f == Filter::Hybrid {
                    Filter::Taa
                } else if f.coverage() == Msaa::Off {
                    f
                } else {
                    Filter::Fxaa
                }
            );
        }
    }
}
impl Filter {
    pub const ALL: [Self; 11] = [
        Self::Off,
        Self::Fxaa,
        Self::Smaa,
        Self::Msaa2,
        Self::Msaa4,
        Self::Msaa8,
        Self::Taa,
        Self::Hybrid,
        Self::TaaSsaa2,
        Self::Ssaa2,
        Self::Ssaa4,
    ];
    pub fn temporal(self) -> bool {
        matches!(
            self,
            Self::Auto | Self::Quality | Self::Taa | Self::Hybrid | Self::TaaSsaa2
        )
    }
    pub fn supersampling(self) -> tileink::scene3d::Supersampling {
        use tileink::scene3d::Supersampling;
        match self {
            Self::Ssaa2 | Self::TaaSsaa2 => Supersampling::Two,
            Self::Ssaa4 => Supersampling::Four,
            _ => Supersampling::Off,
        }
    }
    /// Resolve per device without silently changing the saved preference.
    pub(crate) fn on_device(self, supports: impl FnOnce(Msaa) -> bool) -> Self {
        let mode = match self {
            Self::Quality => Self::Hybrid,
            Self::Performance => Self::Fxaa,
            _ => self,
        };
        if mode.coverage() != Msaa::Off && !supports(mode.coverage()) {
            if mode == Self::Hybrid {
                Self::Taa
            } else {
                Self::Fxaa
            }
        } else {
            mode
        }
    }
    pub fn coverage(self) -> Msaa {
        match self {
            Self::Msaa2 => Msaa::X2,
            Self::Msaa4 | Self::Hybrid => Msaa::X4,
            Self::Msaa8 => Msaa::X8,
            _ => Msaa::Off,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Fxaa => "FXAA",
            Self::Smaa => "SMAA 1x · High",
            Self::Msaa2 => "MSAA 2x",
            Self::Msaa4 => "MSAA 4x",
            Self::Msaa8 => "MSAA 8x",
            Self::Taa => "TAA",
            Self::Auto => "Auto",
            Self::Performance => "Performance",
            Self::Quality => "Quality",
            Self::Hybrid => "TAA + MSAA 4x",
            Self::TaaSsaa2 => "TAA + SSAA 2×2",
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
    #[serde(default, with = "SavedAtmosphere")]
    pub atmosphere: Atmosphere,
    #[serde(default, with = "SavedOcean")]
    pub ocean: Ocean,
    #[serde(default)]
    pub planar_reflections: bool,
    pub intensity: f32,
    pub shadows: bool,
    pub cascades: bool,
    #[serde(default, with = "SavedShadows")]
    pub shadow_quality: ShadowSettings,
    #[serde(default)]
    pub local_shadows: bool,
    #[serde(default)]
    pub dynamic_gi: bool,
    #[serde(default)]
    pub ray_shadows: bool,
    #[serde(default)]
    pub ray_reflections: bool,
    #[serde(default)]
    pub ray_gi: bool,
    #[serde(default)]
    pub dlss_rr: bool,
    #[serde(default, with = "SavedPreset")]
    pub rr_model: RayPreset,
    #[serde(default, with = "SavedResolution")]
    pub dlss_sr: SuperResolution,
    #[serde(default = "unity")]
    pub baked_diffuse: f32,
    #[serde(default = "unity")]
    pub probe_reflections: f32,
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
    /// Incoming solar direction, shared by the rasterizer and probe captures.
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
            filter: Filter::Taa,
            sampling: Sampling::default(),
            exposure: 1.0,
            environment: 0.75,
            direction: -0.65,
            elevation: default_elevation(),
            sky: false,
            atmosphere: Atmosphere::default(),
            ocean: Ocean::default(),
            planar_reflections: false,
            intensity: 4.,
            shadows: true,
            cascades: false,
            shadow_quality: ShadowSettings::default(),
            local_shadows: false,
            dynamic_gi: false,
            ray_shadows: false,
            ray_reflections: false,
            ray_gi: false,
            dlss_rr: false,
            rr_model: RayPreset::Auto,
            dlss_sr: SuperResolution::Off,
            baked_diffuse: 1.,
            probe_reflections: 1.,
            fill: 0.,
            scale: 1.,
            debug: DebugView::Lit,
            lod: 0.,
            contact: 0.08,
            effects: Effects::default(),
        }
    }
}
fn unity() -> f32 {
    1.
}
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Baked {
    pub min: [f32; 3],
    pub max: [f32; 3],
    pub side: u32,
    pub texels: Vec<[f32; 4]>,
}
impl Baked {
    pub fn view(&self, settings: Settings) -> tileink::scene3d::pbr::ProbeGrid<'_> {
        tileink::scene3d::pbr::ProbeGrid {
            min: self.min.into(),
            max: self.max.into(),
            side: self.side,
            texels: &self.texels,
            diffuse: settings.baked_diffuse,
            reflections: settings.probe_reflections,
        }
    }
}
