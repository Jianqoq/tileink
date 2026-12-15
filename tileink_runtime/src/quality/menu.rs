//! Opt-in in-game controls. A draft never mutates the live renderer until
//! Apply succeeds. Device fallbacks leave the player's file untouched.
use super::*;
use bevy_app::{App, Plugin, Startup, Update};
use bevy_ecs::prelude::*;
use bevy_input::{ButtonInput, keyboard::KeyCode};
use bevy_tileink::{
    WindowScene,
    ui::{UiClick, UiNode},
};
use std::path::PathBuf;

pub struct GraphicsMenu {
    pub path: Option<PathBuf>,
}
impl GraphicsMenu {
    pub fn for_game(name: &str) -> Self {
        let path = if std::env::args_os().any(|v| v == "--smoke" || v == "--game-smoke") {
            None
        } else {
            std::env::var_os("LOCALAPPDATA")
                .or_else(|| std::env::var_os("XDG_CONFIG_HOME"))
                .map(PathBuf::from)
                .or_else(|| std::env::var_os("HOME").map(|s| PathBuf::from(s).join(".config")))
                .map(|p| p.join("Tileink").join(name).join("graphics.json"))
        };
        Self { path }
    }
}
impl Plugin for GraphicsMenu {
    fn build(&self, app: &mut App) {
        let saved = self
            .path
            .as_deref()
            .filter(|p| p.is_file())
            .map(Graphics::load)
            .transpose();
        let failed = saved.is_err();
        let profile = saved.unwrap_or_default();
        app.init_resource::<StreamBudget>()
            .insert_resource(MenuState {
                path: self.path.clone(),
                profile,
                draft: profile.unwrap_or_else(|| Graphics::preset(Quality::Medium)),
                open: false,
                focused: Field::Preset,
                failed,
                last_device: None,
            })
            .add_systems(Startup, spawn)
            .add_systems(Update, update);
    }
}
#[derive(Resource)]
pub struct MenuState {
    path: Option<PathBuf>,
    profile: Option<Graphics>,
    draft: Graphics,
    focused: Field,
    last_device: Option<ReconstructionSupport>,
    open: bool,
    failed: bool,
}
impl MenuState {
    pub fn is_open(&self) -> bool {
        self.open
    }
    pub fn saved(&self) -> Option<Graphics> {
        self.profile
    }
}
#[derive(Copy, Clone, PartialEq, Eq)]
enum Field {
    Preset,
    Lighting,
    AntiAlias,
    Sun,
    Reflection,
    Gi,
    Denoise,
    Model,
    Upscale,
    Streaming,
    Fog,
}
const ROWS: [(Field, &str); 11] = [
    (Field::Preset, "Quality preset"),
    (Field::Lighting, "Lighting"),
    (Field::AntiAlias, "Anti-aliasing"),
    (Field::Sun, "Ray-traced sun"),
    (Field::Reflection, "Ray reflections"),
    (Field::Gi, "Indirect light"),
    (Field::Denoise, "Denoiser"),
    (Field::Model, "RR model"),
    (Field::Upscale, "Upscaling"),
    (Field::Streaming, "Streaming budget"),
    (Field::Fog, "Fog quality"),
];
const PRESETS: [Quality; 4] = [Quality::Low, Quality::Medium, Quality::High, Quality::Ultra];
fn cycle<T: PartialEq + Copy>(v: T, items: &[T], dir: i32) -> T {
    let at = items
        .iter()
        .position(|x| *x == v)
        .map_or(if dir < 0 { 0 } else { -1 }, |i| i as i32);
    items[(at + dir).rem_euclid(items.len() as i32) as usize]
}
impl Field {
    // Keep row positions stable while toggling effects, including on NRD-only devices.
    fn visible(self, s: ReconstructionSupport) -> bool {
        match self {
            Self::Model => s.dlss_rr,
            Self::Denoise => s.nrd || s.dlss_rr,
            Self::Upscale => s.dlss_sr || s.fsr,
            _ => true,
        }
    }
    fn available(self, p: Graphics, s: ReconstructionSupport) -> bool {
        let hybrid = p.lighting == LightingMode::Hybrid;
        let tracing = !hybrid || (p.ray_shadows || p.ray_reflections || p.gi == Indirect::Rays);
        match self {
            Self::Sun | Self::Reflection | Self::Gi => hybrid,
            Self::Model => {
                s.dlss_rr && tracing && p.denoiser.resolve(s) == Denoiser::Reconstruction
            }
            Self::Denoise => (s.dlss_rr || s.nrd) && tracing,
            Self::Upscale => s.dlss_sr || s.fsr,
            Self::AntiAlias => {
                !(s.supports(p.sr, false) && p.sr != SuperResolution::Off
                    || Self::Model.available(p, s))
            }
            _ => true,
        }
    }
    fn change(self, p: &mut Graphics, s: ReconstructionSupport, d: i32) {
        if !self.available(*p, s) {
            return;
        }
        match self {
            Self::Preset => {
                let next = cycle(*p, &PRESETS.map(Graphics::preset), d);
                *p = next;
            }
            Self::Fog => p.fog_quality = cycle(p.fog_quality, &FogQuality::ALL, d),
            Self::Lighting => {
                p.lighting = cycle(p.lighting, &[LightingMode::Hybrid, LightingMode::Path], d)
            }
            Self::AntiAlias => {
                let available = Filter::ALL
                    .into_iter()
                    .filter(|m| m.available(s))
                    .collect::<Vec<_>>();
                p.filter = cycle(p.filter, &available, d);
            }
            Self::Sun => p.ray_shadows = !p.ray_shadows,
            Self::Reflection => p.ray_reflections = !p.ray_reflections,
            Self::Gi => {
                p.gi = cycle(p.gi, &[Indirect::Off, Indirect::Rays], d);
            }
            Self::Denoise => {
                p.denoiser = cycle(
                    p.denoiser.resolve(s),
                    &Denoiser::choices(s).collect::<Vec<_>>(),
                    d,
                )
            }
            Self::Model => {
                p.model = cycle(
                    p.model,
                    &[RayPreset::Auto, RayPreset::D, RayPreset::E, RayPreset::F],
                    d,
                )
            }
            Self::Upscale => {
                let rr = Self::Model.available(*p, s);
                let available = [
                    SuperResolution::Off,
                    SuperResolution::FsrQuality,
                    SuperResolution::FsrBalanced,
                    SuperResolution::FsrPerformance,
                    SuperResolution::Quality,
                    SuperResolution::Balanced,
                    SuperResolution::Performance,
                ]
                .into_iter()
                .filter(|&m| s.supports(m, rr))
                .collect::<Vec<_>>();
                p.sr = cycle(p.sr, &available, d)
            }
            Self::Streaming => {
                p.streaming = cycle(
                    p.streaming,
                    &[Budget::Small, Budget::Medium, Budget::Large, Budget::Ultra],
                    d,
                )
            }
        }
    }
    fn value(self, p: Graphics, s: ReconstructionSupport) -> String {
        let switch = |v| if v { "On".to_owned() } else { "Off".to_owned() };
        match self {
            Self::Preset => PRESETS
                .into_iter()
                .find(|&v| Graphics::preset(v) == p)
                .map_or_else(|| "Custom".into(), |v| format!("{v:?}")),
            Self::Fog => format!("{:?}", p.fog_quality),
            Self::Lighting => match p.lighting {
                LightingMode::Hybrid => "Hybrid RT",
                LightingMode::Path => "Path tracing",
            }
            .into(),
            Self::AntiAlias => {
                if self.available(p, s) {
                    format!("{:?}", p.filter).to_uppercase()
                } else {
                    "DLSS".into()
                }
            }
            Self::Sun => switch(p.ray_shadows && self.available(p, s)),
            Self::Reflection => switch(p.ray_reflections && self.available(p, s)),
            Self::Gi => format!("{:?}", p.gi),
            Self::Denoise => if self.available(p, s) {
                p.denoiser.resolve(s).label()
            } else {
                "—"
            }
            .into(),
            Self::Model => {
                if self.available(p, s) {
                    format!("{:?}", p.model)
                } else {
                    "—".into()
                }
            }
            Self::Upscale => p.sr.label().into(),
            Self::Streaming => format!("{} MiB", p.streaming.mib()),
        }
    }
}
#[derive(Component, Copy, Clone)]
enum Part {
    Panel,
    Heading,
    Hint,
    Label(Field),
    Value(Field),
    Apply,
    Cancel,
}
fn spawn(mut commands: Commands) {
    let mut add = |part, text: &str, offset, size, order, action: String| {
        commands.spawn((
            part,
            UiNode {
                visible: false,
                offset,
                size,
                text: text.into(),
                action,
                order,
                font_size: 14.,
                foreground: [217, 232, 243, 255],
                background: [0; 4],
                radius: 7.,
                ..Default::default()
            },
        ));
    };
    add(Part::Panel, "", [0., 0.], [436., 510.], 800, String::new());
    add(
        Part::Heading,
        "Graphics",
        [0., -219.],
        [400., 34.],
        801,
        String::new(),
    );
    for (i, (field, label)) in ROWS.iter().copied().enumerate() {
        let y = i as f32 * 32. - 173.;
        add(
            Part::Label(field),
            label,
            [-96., y],
            [190., 31.],
            802,
            String::new(),
        );
        add(
            Part::Value(field),
            "",
            [100., y],
            [184., 29.],
            803,
            format!("graphics.{i}"),
        );
    }
    add(Part::Hint, "", [0., 176.], [418., 28.], 803, String::new());
    add(
        Part::Cancel,
        "Cancel",
        [-94., 214.],
        [170., 34.],
        804,
        "graphics.cancel".into(),
    );
    add(
        Part::Apply,
        "Apply",
        [94., 214.],
        [170., 34.],
        804,
        "graphics.apply".into(),
    );
}
fn update(
    mut state: ResMut<MenuState>,
    mut window: ResMut<WindowScene>,
    mut budget: ResMut<StreamBudget>,
    support: Option<Res<ReconstructionSupport>>,
    keys: Res<ButtonInput<KeyCode>>,
    mut clicks: MessageReader<UiClick>,
    mut parts: Query<(&Part, &mut UiNode)>,
) {
    let device = support.as_deref().copied().unwrap_or_default();
    if state.last_device != Some(device) {
        state.last_device = Some(device);
        if let Some(p) = state.profile {
            p.apply(&mut window.settings, &mut budget, device);
        }
    }
    let toggle = keys.just_pressed(KeyCode::KeyG);
    if !state.open {
        clicks.clear();
        if !toggle {
            return;
        }
        state.draft = state
            .profile
            .unwrap_or_else(|| Graphics::from_scene(&window.settings, budget.limit_bytes));
        state.open = true;
    } else {
        let mut cancel = toggle || keys.just_pressed(KeyCode::Escape);
        let mut apply = keys.just_pressed(KeyCode::Enter);
        for event in clicks.read() {
            let Ok((part, node)) = parts.get(event.entity) else {
                continue;
            };
            if !node.enabled || !node.visible {
                continue;
            }
            match *part {
                Part::Apply => apply = true,
                Part::Cancel => cancel = true,
                Part::Value(field) => {
                    state.focused = field;
                    field.change(&mut state.draft, device, 1);
                }
                _ => {}
            }
        }
        let key = |k| i32::from(keys.just_pressed(k));
        let vertical = key(KeyCode::ArrowDown) - key(KeyCode::ArrowUp);
        let horizontal = key(KeyCode::ArrowRight) - key(KeyCode::ArrowLeft);
        if vertical != 0 {
            let enabled = ROWS
                .iter()
                .map(|r| r.0)
                .filter(|f| f.available(state.draft, device))
                .collect::<Vec<_>>();
            state.focused = cycle(state.focused, &enabled, vertical);
        }
        if horizontal != 0 {
            state.focused.change(&mut state.draft, device, horizontal);
        }
        if cancel {
            state.open = false;
        } else if apply {
            state.failed = state
                .path
                .as_deref()
                .is_some_and(|path| state.draft.save(path).is_err());
            if !state.failed {
                state.profile = Some(state.draft);
                state.draft.apply(&mut window.settings, &mut budget, device);
                state.open = false;
            }
        }
    }
    let rows = ROWS
        .map(|(field, _)| field)
        .into_iter()
        .filter(|f| f.visible(device));
    let trim = (ROWS.len() - rows.clone().count()) as f32 * 16.;
    for (part, mut node) in &mut parts {
        node.visible = state.open;
        if !node.visible {
            continue;
        }
        match *part {
            Part::Label(f) | Part::Value(f) => {
                let Some(i) = rows.clone().position(|r| r == f) else {
                    node.visible = false;
                    continue;
                };
                node.offset[1] = i as f32 * 32. - 173. + trim;
            }
            Part::Panel => node.size[1] = 510. - 2. * trim,
            Part::Heading => node.offset[1] = -219. + trim,
            Part::Hint => node.offset[1] = 176. - trim,
            Part::Apply | Part::Cancel => node.offset[1] = 214. - trim,
        }
        let accent = [103, 231, 207, 255];
        let fill = [38, 59, 73, 255];
        match *part {
            Part::Panel => {
                node.background = [13, 28, 42, 248];
                node.radius = 18.;
            }
            Part::Heading => {
                node.font_size = 22.;
                node.foreground = [247, 249, 251, 255];
            }
            Part::Hint => {
                node.font_size = 12.;
                node.foreground = [167, 190, 203, 255];
                node.text = if state.failed {
                    "Check preferences file or folder permissions"
                } else {
                    "Arrow keys to adjust    /    Enter to apply    /    G to close"
                }
                .into();
            }
            Part::Label(f) => {
                node.foreground = if state.focused == f {
                    accent
                } else {
                    [201, 217, 227, 255]
                };
            }
            Part::Value(f) => {
                node.text = f.value(state.draft, device);
                node.enabled = f.available(state.draft, device);
                node.background = if f == state.focused {
                    [27, 91, 92, 255]
                } else {
                    fill
                };
                node.foreground = if node.enabled {
                    [239, 248, 251, 255]
                } else {
                    [134, 158, 172, 255]
                };
            }
            Part::Apply => {
                node.background = accent;
                node.foreground = [12, 38, 44, 255];
            }
            Part::Cancel => node.background = fill,
        }
    }
}

#[test]
fn fog_cycles_without_ray_support_and_only_changes_the_draft_budget() {
    let support = ReconstructionSupport::default();
    let mut value = Graphics::preset(Quality::Low);
    let initial = value;
    Field::Fog.change(&mut value, support, -1);
    assert_eq!(
        value,
        Graphics {
            fog_quality: FogQuality::Ultra,
            ..initial
        }
    );
    Field::Fog.change(&mut value, support, 1);
    assert_eq!(value, initial);
}

#[test]
fn nrd_only_devices_hide_unsupported_reconstruction() {
    let s = ReconstructionSupport {
        nrd: true,
        ..Default::default()
    };
    assert!(Field::Sun.visible(s) && Field::Denoise.visible(s));
    assert!(!Field::Model.visible(s) && !Field::Upscale.visible(s));
    assert!(Field::Sun.visible(ReconstructionSupport::default()));
}

#[test]
fn path_denoiser_is_selectable_without_hybrid_effects() {
    let mut p = Graphics::preset(Quality::Low);
    p.lighting = LightingMode::Path;
    p.denoiser = Denoiser::Off;
    let mut s = ReconstructionSupport {
        nrd: true,
        ..Default::default()
    };
    assert!(Field::Denoise.available(p, s));
    Field::Denoise.change(&mut p, s, 1);
    assert_eq!(p.denoiser, Denoiser::Nrd);
    Field::Denoise.change(&mut p, s, 1);
    assert_eq!(p.denoiser, Denoiser::Off);
    s.dlss_rr = true;
    Field::Denoise.change(&mut p, s, -1);
    assert_eq!(p.denoiser, Denoiser::Reconstruction);
    assert!(Field::Model.available(p, s));
    Field::Denoise.change(&mut p, s, 1);
    assert!(!Field::Model.available(p, s));
}
