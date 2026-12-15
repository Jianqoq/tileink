//! Player preferences for Studio Play and standalone Bevy games.
//! Only fields owned by this profile are applied. Weather, camera, materials
//! and post effects remain under project control.
use crate::editor::partition::StreamBudget;
use bevy_tileink::{Filter, ReconstructionSupport, Settings, SuperResolution};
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
    #[serde(default, with = "bevy_tileink::settings::SavedFogQuality")]
    pub fog_quality: FogQuality,
    pub filter: Filter,
    #[serde(with = "bevy_tileink::settings::SavedResolution")]
    pub sr: SuperResolution,
    pub streaming: Budget,
}
impl Graphics {
    pub fn preset(level: Quality) -> Self {
        let (filter, streaming) = match level {
            Quality::Low => (Filter::Off, Budget::Small),
            Quality::Medium => (Filter::Fsr, Budget::Medium),
            Quality::High => (Filter::Fsr, Budget::Large),
            Quality::Ultra => (Filter::Fsr, Budget::Ultra),
        };
        Self {
            fog_quality: match level {
                Quality::Low => FogQuality::Low,
                Quality::Medium => FogQuality::Medium,
                Quality::High => FogQuality::High,
                Quality::Ultra => FogQuality::Ultra,
            },
            filter,
            streaming,
            sr: SuperResolution::Off,
        }
    }
    pub fn from_scene(s: &Settings, limit: u64) -> Self {
        Self {
            filter: s.filter,
            fog_quality: s.effects.fog_quality,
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
        s.upscale = if support.supports(self.sr) {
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
    fn fog_only_edit_roundtrips_custom_allocation_without_quantizing() {
        let mut scene = Settings {
            lod: 0.034,
            ..Default::default()
        };
        let exact = (197 << 20) + 37;
        let mut stream = StreamBudget::default();
        stream.limit_bytes = exact;
        let mut draft = Graphics::from_scene(&scene, exact);
        draft.fog_quality = FogQuality::Low;
        let loaded: Graphics =
            serde_json::from_slice(&serde_json::to_vec(&draft).unwrap()).unwrap();
        for fsr in [false, true] {
            loaded.apply(
                &mut scene,
                &mut stream,
                ReconstructionSupport {
                    fsr,
                    ..Default::default()
                },
            );
            assert_eq!(scene.effects.fog_quality, FogQuality::Low);
            assert_eq!(scene.lod, 0.034);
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
    fn presets_bound_streaming_allocations() {
        let mut s = Settings::default();
        let mut budget = StreamBudget::default();
        let mut old = 0;
        for q in [Quality::Low, Quality::Medium, Quality::High, Quality::Ultra] {
            let p = Graphics::preset(q);
            p.apply(&mut s, &mut budget, ReconstructionSupport::default());
            assert!(budget.limit_bytes > old);
            assert_eq!(budget.limit_bytes, u64::from(p.streaming.mib()) << 20);
            assert_eq!(Graphics::from_scene(&s, budget.limit_bytes), p);
            old = budget.limit_bytes;
        }
    }
}
