use tileink::scene3d::{DebugView, Msaa, pbr::Effects};

// Keep the native renderer independent of Bevy document serialization.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(remote = "Effects")]
struct SavedEffects {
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
    Off,
    Fxaa,
    Smaa,
    Msaa2,
    Msaa4,
    Msaa8,
    Taa,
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
        for f in Filter::ALL {
            assert_eq!(f.on_device(|_| true), f);
            let fallback = f.on_device(|_| false);
            assert_eq!(
                fallback,
                if f.coverage() == Msaa::Off {
                    f
                } else {
                    Filter::Fxaa
                }
            );
        }
    }
}
impl Filter {
    pub const ALL: [Self; 7] = [
        Self::Off,
        Self::Fxaa,
        Self::Smaa,
        Self::Msaa2,
        Self::Msaa4,
        Self::Msaa8,
        Self::Taa,
    ];
    /// Resolve per device without silently changing the saved preference.
    pub(crate) fn on_device(self, supports: impl FnOnce(Msaa) -> bool) -> Self {
        if self.coverage() != Msaa::Off && !supports(self.coverage()) {
            Self::Fxaa
        } else {
            self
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
            Self::Fxaa => "FXAA",
            Self::Smaa => "SMAA 1x · High",
            Self::Msaa2 => "MSAA 2x",
            Self::Msaa4 => "MSAA 4x",
            Self::Msaa8 => "MSAA 8x",
            Self::Taa => "TAA",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Settings {
    pub filter: Filter,
    pub exposure: f32,
    pub environment: f32,
    pub direction: f32,
    pub intensity: f32,
    pub shadows: bool,
    pub cascades: bool,
    pub fill: f32,
    pub scale: f32,
    #[serde(skip)]
    pub debug: DebugView,
    pub lod: f32,
    pub contact: f32,
    #[serde(default, with = "SavedEffects")]
    pub effects: Effects,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            filter: Filter::Fxaa,
            exposure: 1.0,
            environment: 0.75,
            direction: -0.65,
            intensity: 4.,
            shadows: true,
            cascades: false,
            fill: 0.,
            scale: 1.,
            debug: DebugView::Lit,
            lod: 0.,
            contact: 0.08,
            effects: Effects::default(),
        }
    }
}
