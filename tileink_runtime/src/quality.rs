//! Player preferences for Studio Play and standalone Bevy games.
//! Only fields owned by this profile are applied. Weather, camera, materials
//! and post effects remain under project control.
use crate::editor::partition::StreamBudget;
use bevy_tileink::{Filter, RayPreset, ReconstructionSupport, Settings, SuperResolution};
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
pub enum Shadows {
    Off,
    Low,
    Medium,
    High,
    Ultra,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Indirect {
    Off,
    Probes,
    Rays,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Denoiser {
    Nrd,
    Reconstruction,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Budget {
    Small,
    Medium,
    Large,
    Ultra,
}
impl Budget {
    pub const fn mib(self) -> u32 {
        match self {
            Self::Small => 128,
            Self::Medium => 256,
            Self::Large => 512,
            Self::Ultra => 1024,
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Graphics {
    pub shadows: Shadows,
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
        let (shadows, filter, gi, streaming) = match level {
            Quality::Low => (Shadows::Low, Filter::Fxaa, Indirect::Off, Budget::Small),
            Quality::Medium => (Shadows::Medium, Filter::Taa, Indirect::Off, Budget::Medium),
            Quality::High => (Shadows::High, Filter::Taa, Indirect::Probes, Budget::Large),
            Quality::Ultra => (Shadows::Ultra, Filter::Taa, Indirect::Probes, Budget::Ultra),
        };
        Self {
            shadows,
            fog_quality: match level {
                Quality::Low => FogQuality::Low,
                Quality::Medium => FogQuality::Medium,
                Quality::High => FogQuality::High,
                Quality::Ultra => FogQuality::Ultra,
            },
            filter,
            gi,
            streaming,
            ray_shadows: false,
            ray_reflections: false,
            denoiser: Denoiser::Nrd,
            model: RayPreset::Auto,
            sr: SuperResolution::Off,
        }
    }
    pub fn from_scene(s: &Settings, limit: u64) -> Self {
        let q = s.shadow_quality;
        Self {
            shadows: if !s.shadows {
                Shadows::Off
            } else if q.virtual_pages && q.atlas_limit >= 8192 {
                Shadows::Ultra
            } else if q.virtual_pages {
                Shadows::High
            } else if q.resolution <= 512 {
                Shadows::Low
            } else {
                Shadows::Medium
            },
            filter: s.filter,
            fog_quality: s.effects.fog_quality,
            ray_shadows: s.ray_shadows,
            ray_reflections: s.ray_reflections,
            gi: if s.ray_gi {
                Indirect::Rays
            } else if s.dynamic_gi {
                Indirect::Probes
            } else {
                Indirect::Off
            },
            denoiser: if s.dlss_rr {
                Denoiser::Reconstruction
            } else {
                Denoiser::Nrd
            },
            model: s.rr_model,
            sr: s.dlss_sr,
            streaming: match limit >> 20 {
                0..=128 => Budget::Small,
                129..=256 => Budget::Medium,
                257..=512 => Budget::Large,
                _ => Budget::Ultra,
            },
        }
    }
    /// Resolve device-dependent choices without changing the persisted request.
    pub fn apply(
        self,
        s: &mut Settings,
        budget: &mut StreamBudget,
        support: ReconstructionSupport,
    ) {
        let (edge, atlas, pages) = match self.shadows {
            Shadows::Off | Shadows::Low => (512, 1024, false),
            Shadows::Medium => (1024, 2048, false),
            Shadows::High => (2048, 4096, true),
            Shadows::Ultra => (4096, 8192, true),
        };
        s.effects.fog_quality = self.fog_quality;
        s.shadows = self.shadows != Shadows::Off;
        s.cascades = s.shadows;
        s.shadow_quality.resolution = edge;
        s.shadow_quality.atlas_limit = atlas;
        s.shadow_quality.virtual_pages = pages;
        budget.limit_bytes = u64::from(self.streaming.mib()) << 20;
        let rays = support.nrd || support.dlss_rr;
        s.ray_shadows = s.shadows && self.ray_shadows && rays;
        s.ray_reflections = self.ray_reflections && rays;
        s.ray_gi = self.gi == Indirect::Rays && rays;
        s.dynamic_gi = self.gi != Indirect::Off && !s.ray_gi;
        s.rr_model = self.model;
        s.dlss_rr = (s.ray_shadows || s.ray_reflections || s.ray_gi)
            && support.dlss_rr
            && (self.denoiser == Denoiser::Reconstruction || !support.nrd);
        s.dlss_sr = if support.dlss_sr {
            self.sr
        } else {
            SuperResolution::Off
        };
        s.filter = if s.dlss_rr || s.dlss_sr != SuperResolution::Off {
            Filter::Taa
        } else {
            self.filter
        };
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
        assert!(s.dynamic_gi && !s.ray_gi && !s.ray_shadows && !s.dlss_rr);
        assert_eq!(s.dlss_sr, SuperResolution::Off);
        assert_eq!(p, Graphics::load(&path)?);
        p.apply(
            &mut s,
            &mut b,
            ReconstructionSupport {
                dlss_rr: true,
                nrd: true,
                dlss_sr: true,
            },
        );
        assert!(s.dlss_rr && s.ray_shadows && s.ray_gi && !s.dynamic_gi);
        assert_eq!(s.rr_model, RayPreset::F);
        assert_eq!(s.exposure, 2.);
        std::fs::write(&path, "{}")?;
        assert!(Graphics::load(&path).is_err());
        Ok(())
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
    fn presets_bound_actual_shadow_and_streaming_allocations() {
        let mut s = Settings::default();
        let mut budget = StreamBudget::default();
        let mut old = 0;
        for q in [Quality::Low, Quality::Medium, Quality::High, Quality::Ultra] {
            let p = Graphics::preset(q);
            p.apply(&mut s, &mut budget, ReconstructionSupport::default());
            assert!(s.shadow_quality.valid() && s.shadow_quality.atlas_limit > old);
            assert_eq!(budget.limit_bytes, u64::from(p.streaming.mib()) << 20);
            assert_eq!(Graphics::from_scene(&s, budget.limit_bytes), p);
            old = s.shadow_quality.atlas_limit;
        }
    }
}
