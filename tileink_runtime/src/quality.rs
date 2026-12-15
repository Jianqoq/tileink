//! Player preferences for Studio Play and standalone Bevy games.
//! Only fields owned by this profile are applied. Weather, camera, materials
//! and post effects remain under project control.
use crate::editor::partition::StreamBudget;
use bevy_tileink::{
    Filter, LightingMode, RayPreset, ReconstructionSupport, Settings, SuperResolution,
};
use serde::{Deserialize, Serialize};
use std::path::Path;
use tileink::scene3d::pbr::FogQuality;

mod menu;
pub use menu::{GraphicsMenu, MenuState};
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Quality {
    Low,
    Medium,
    High,
    Ultra,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Indirect {
    Off,
    Rays,
}
pub use bevy_tileink::Denoiser;
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Budget {
    Exact(u64),
    Small,
    Medium,
    Large,
    Ultra,
}
impl Budget {
    pub const fn bytes(self) -> u64 {
        match self {
            Self::Exact(bytes) => bytes,
            _ => (self.mib() as u64) << 20,
        }
    }
    pub const fn mib(self) -> u32 {
        match self {
            Self::Exact(bytes) => (bytes >> 20) as u32,
            Self::Small => 128,
            Self::Medium => 256,
            Self::Large => 512,
            Self::Ultra => 1024,
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Graphics {
    #[serde(default)]
    pub lighting: LightingMode,
    #[serde(default, with = "bevy_tileink::settings::SavedFogQuality")]
    pub fog_quality: FogQuality,
    pub filter: Filter,
    pub ray_shadows: bool,
    pub ray_reflections: bool,
    pub gi: Indirect,
    pub denoiser: Denoiser,
    #[serde(with = "bevy_tileink::settings::SavedPreset")]
    pub model: RayPreset,
    #[serde(with = "bevy_tileink::settings::SavedResolution")]
    pub sr: SuperResolution,
    pub streaming: Budget,
}
impl Graphics {
    pub fn preset(level: Quality) -> Self {
        let (filter, gi, streaming) = match level {
            Quality::Low => (Filter::Off, Indirect::Off, Budget::Small),
            Quality::Medium => (Filter::Fsr, Indirect::Off, Budget::Medium),
            Quality::High => (Filter::Fsr, Indirect::Rays, Budget::Large),
            Quality::Ultra => (Filter::Fsr, Indirect::Rays, Budget::Ultra),
        };
        Self {
            lighting: LightingMode::Hybrid,
            fog_quality: match level {
                Quality::Low => FogQuality::Low,
                Quality::Medium => FogQuality::Medium,
                Quality::High => FogQuality::High,
                Quality::Ultra => FogQuality::Ultra,
            },
            filter,
            gi,
            streaming,
            ray_shadows: true,
            ray_reflections: false,
            denoiser: Denoiser::Nrd,
            model: RayPreset::Auto,
            sr: SuperResolution::Off,
        }
    }
    pub fn from_scene(s: &Settings, limit: u64) -> Self {
        Self {
            lighting: s.lighting,
            filter: s.filter,
            fog_quality: s.effects.fog_quality,
            ray_shadows: s.ray_shadows,
            ray_reflections: s.ray_reflections,
            gi: if s.ray_gi {
                Indirect::Rays
            } else {
                Indirect::Off
            },
            denoiser: s.denoiser,
            model: s.rr_model,
            sr: s.upscale,
            streaming: [Budget::Small, Budget::Medium, Budget::Large, Budget::Ultra]
                .into_iter()
                .find(|p| p.bytes() == limit)
                .unwrap_or(Budget::Exact(limit)),
        }
    }
    /// Resolve device-dependent choices without changing the persisted request.
    pub fn apply(
        self,
        s: &mut Settings,
        budget: &mut StreamBudget,
        support: ReconstructionSupport,
    ) {
        s.effects.fog_quality = self.fog_quality;
        budget.limit_bytes = self.streaming.bytes();
        s.lighting = self.lighting;
        s.ray_shadows = self.ray_shadows;
        s.ray_reflections = self.ray_reflections;
        s.ray_gi = self.gi == Indirect::Rays;
        s.rr_model = self.model;
        // A temporary SDK fallback must not overwrite the next saved profile.
        s.denoiser = self.denoiser;
        s.upscale = if support.supports(
            self.sr,
            s.active_denoiser(support) == Denoiser::Reconstruction,
        ) {
            self.sr
        } else {
            SuperResolution::Off
        };
        s.filter = self.filter;
    }
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        Ok(serde_json::from_reader(std::fs::File::open(path)?)?)
    }
    pub fn save(self, path: &Path) -> anyhow::Result<()> {
        let dir = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        std::fs::create_dir_all(dir)?;
        let mut f = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer_pretty(&mut f, &self)?;
        f.as_file().sync_all()?;
        f.persist(path)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unsupported_choices_are_preserved_and_do_not_change_scene_authorship() -> anyhow::Result<()>
    {
        let mut p = Graphics::preset(Quality::High);
        p.ray_shadows = true;
        p.denoiser = Denoiser::Reconstruction;
        p.sr = SuperResolution::Quality;
        p.gi = Indirect::Rays;
        p.model = RayPreset::F;
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("prefs/graphics.json");
        p.save(&path)?;
        let mut s = Settings {
            exposure: 2.,
            ..Default::default()
        };
        let mut b = StreamBudget::default();
        p.apply(&mut s, &mut b, ReconstructionSupport::default());
        assert_eq!(s.denoiser, Denoiser::Reconstruction);
        assert!(s.ray_gi && s.ray_shadows);
        assert_eq!(
            s.active_denoiser(ReconstructionSupport::default()),
            Denoiser::Off
        );
        assert_eq!(s.upscale, SuperResolution::Off);
        assert_eq!(p, Graphics::load(&path)?);
        p.apply(
            &mut s,
            &mut b,
            ReconstructionSupport {
                dlss_rr: true,
                nrd: true,
                dlss_sr: true,
                ..Default::default()
            },
        );
        assert!(s.denoiser == Denoiser::Reconstruction && s.ray_shadows && s.ray_gi);
        assert_eq!(s.rr_model, RayPreset::F);
        assert_eq!(s.exposure, 2.);
        std::fs::write(&path, "{}")?;
        assert!(Graphics::load(&path).is_err());
        Ok(())
    }
    #[test]
    fn fog_only_edit_roundtrips_custom_allocation_without_quantizing() {
        let mut scene = Settings::default();
        scene.sun_radius = 0.034;
        let mut stream = StreamBudget::default();
        let exact = (197 << 20) + 37;
        stream.limit_bytes = exact;
        let mut draft = Graphics::from_scene(&scene, exact);
        draft.fog_quality = FogQuality::Low;
        let loaded: Graphics =
            serde_json::from_slice(&serde_json::to_vec(&draft).unwrap()).unwrap();
        for nrd in [false, true] {
            loaded.apply(
                &mut scene,
                &mut stream,
                ReconstructionSupport {
                    nrd,
                    ..Default::default()
                },
            );
            assert_eq!(scene.effects.fog_quality, FogQuality::Low);
            assert_eq!(scene.sun_radius, 0.034);
            assert_eq!(stream.limit_bytes, exact);
        }
    }
    #[test]
    fn independent_fog_choice_survives_profiles_and_preserves_weather() {
        let mut s = Settings::default();
        s.effects.fog = 0.015;
        let mut profile = Graphics::preset(Quality::Low);
        profile.fog_quality = FogQuality::Ultra;
        let mut b = StreamBudget::default();
        profile.apply(&mut s, &mut b, ReconstructionSupport::default());
        assert_eq!(s.effects.fog, 0.015);
        assert_eq!(s.effects.fog_quality, FogQuality::Ultra);
        assert_eq!(Graphics::from_scene(&s, b.limit_bytes), profile);
        let mut v = serde_json::to_value(profile).unwrap();
        v.as_object_mut().unwrap().remove("fog_quality");
        assert_eq!(
            serde_json::from_value::<Graphics>(v).unwrap().fog_quality,
            FogQuality::High
        );
    }
    #[test]
    fn presets_keep_ray_shadows_and_bound_streaming_allocations() {
        let mut s = Settings::default();
        let mut budget = StreamBudget::default();
        let mut old = 0;
        for q in [Quality::Low, Quality::Medium, Quality::High, Quality::Ultra] {
            let p = Graphics::preset(q);
            p.apply(&mut s, &mut budget, ReconstructionSupport::default());
            assert!(s.ray_shadows && budget.limit_bytes > old);
            assert_eq!(budget.limit_bytes, u64::from(p.streaming.mib()) << 20);
            assert_eq!(Graphics::from_scene(&s, budget.limit_bytes), p);
            old = budget.limit_bytes;
        }
    }
}
