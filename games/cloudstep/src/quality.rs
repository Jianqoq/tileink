//! The same pause menu runs in Studio and the desktop game. Keep the player's
//! preference when moving between devices, even if this one needs a fallback.
use super::*;
use tileink_runtime::bevy_tileink::{
    Denoiser, RayPreset, ReconstructionSupport, WindowScene,
    settings::Settings,
    ui::{UiClick, UiNode},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) enum Shadows {
    Off,
    Nrd,
    Dlss(#[serde(with = "tileink_runtime::bevy_tileink::settings::SavedPreset")] RayPreset),
}
impl Shadows {
    fn resolve(self, support: ReconstructionSupport) -> Self {
        match self {
            Self::Off => Self::Off,
            Self::Dlss(_) if support.dlss_rr => self,
            _ if support.nrd => Self::Nrd,
            _ => Self::Off,
        }
    }
    fn apply(self, s: &mut Settings) {
        s.ray_shadows = self != Self::Off;
        s.denoiser = match self {
            Self::Off => Denoiser::Off,
            Self::Nrd => Denoiser::Nrd,
            Self::Dlss(_) => Denoiser::Reconstruction,
        };
        if let Self::Dlss(p) = self {
            s.rr_model = p;
        }
    }
}
#[derive(Component, Clone, Copy)]
pub(super) enum Choice {
    Label,
    Off,
    Nrd,
    Dlss,
    Model(RayPreset),
}

pub(super) fn spawn(mut commands: Commands) {
    use Choice::*;
    let mut add = |choice, text: &str, x, y, w| {
        commands.spawn((
            choice,
            UiNode {
                text: text.into(),
                size: [w, 34.],
                offset: [x, y],
                action: if matches!(choice, Label) {
                    String::new()
                } else {
                    format!("cloudstep.quality.{text}")
                },
                visible: false,
                font_size: 14.,
                radius: 12.,
                ..Default::default()
            },
        ));
    };
    add(Label, "Ray shadows", -119., 152., 134.);
    add(Off, "Off", -16., 152., 58.);
    add(Nrd, "NRD", 53., 152., 68.);
    add(Dlss, "DLSS RR", 140., 152., 92.);
    for (i, preset) in [RayPreset::Auto, RayPreset::D, RayPreset::E, RayPreset::F]
        .into_iter()
        .enumerate()
    {
        add(
            Model(preset),
            &format!("{preset:?}"),
            (i as f32 - 1.5) * 94.,
            192.,
            88.,
        );
    }
}
pub(super) fn update(
    run: Res<Run>,
    support: Res<ReconstructionSupport>,
    mut profile: ResMut<save::Profile>,
    mut window: ResMut<WindowScene>,
    mut buttons: Query<(&Choice, &mut UiNode)>,
    mut clicks: MessageReader<UiClick>,
) {
    use Choice::*;
    let open = run.screen == Screen::Paused && (support.nrd || support.dlss_rr);
    for event in clicks.read() {
        if !open {
            continue;
        }
        let Ok((choice, node)) = buttons.get(event.entity) else {
            continue;
        };
        if !node.visible || node.action != event.action {
            continue;
        }
        profile.shadows = Some(match choice {
            Off => Shadows::Off,
            Nrd if support.nrd => Shadows::Nrd,
            Dlss if support.dlss_rr => Shadows::Dlss(window.settings.rr_model),
            Model(p) if support.dlss_rr => Shadows::Dlss(*p),
            _ => continue,
        });
    }
    // The level loader can swap the entire set of lighting values at any tick.
    if let Some(pref) = profile.shadows {
        let mut settings = window.settings;
        pref.resolve(*support).apply(&mut settings);
        if settings != window.settings {
            window.settings = settings;
        }
    }
    let s = window.settings;
    let rr = s.ray_shadows && s.denoiser == Denoiser::Reconstruction && support.dlss_rr;
    for (choice, mut node) in &mut buttons {
        node.visible = open
            && match choice {
                Nrd => support.nrd,
                Dlss => support.dlss_rr,
                Model(_) => rr,
                _ => true,
            };
        if !node.visible {
            continue;
        }
        let selected = match choice {
            Label => false,
            Off => !s.ray_shadows,
            Nrd => s.ray_shadows && !rr,
            Dlss => rr,
            Model(p) => *p == s.rr_model,
        };
        node.foreground = if selected {
            [15, 39, 57, 255]
        } else {
            [239, 246, 255, 255]
        };
        node.background = if selected {
            [92, 235, 220, 255]
        } else {
            [18, 31, 57, 240]
        };
    }
}

#[test]
fn unavailable_model_never_activates_raw_rays() {
    let p = Shadows::Dlss(RayPreset::E);
    let mut support = ReconstructionSupport::default();
    assert_eq!(p.resolve(support), Shadows::Off);
    support.nrd = true;
    assert_eq!(p.resolve(support), Shadows::Nrd);
    support.dlss_rr = true;
    let mut s = Settings::default();
    p.resolve(support).apply(&mut s);
    assert!(s.denoiser == Denoiser::Reconstruction && s.ray_shadows);
    assert_eq!(s.rr_model, RayPreset::E);
    Shadows::Off.apply(&mut s);
    assert!(!s.ray_shadows && s.denoiser == Denoiser::Off);
    assert_eq!(
        serde_json::from_str::<Shadows>(&serde_json::to_string(&p).unwrap()).unwrap(),
        p
    );
}
