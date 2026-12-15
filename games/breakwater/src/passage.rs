//! A smooth weather front moves across the chain. Keep the starting
//! forecast from the scene so the editor and the first game frame agree.
use super::*;
use bevy_time::Virtual;
use tileink_runtime::bevy_tileink::{Weather, WindowScene, ui::UiNode};
use tileink_runtime::quality::MenuState;

#[derive(Resource, Default)]
pub struct Passage {
    period: f32,
    base: Weather,
    pub storm: f32,
    override_until: Option<(bool, f32)>,
    paused: bool,
}
#[derive(Component, Clone, Copy)]
pub(super) enum Readout {
    Lights,
    Sky,
    Action,
}
pub(super) fn start(mut commands: Commands, window: Res<WindowScene>, mut sky: ResMut<Passage>) {
    sky.base = window.settings.weather;
    for (part, anchor, offset, width) in [
        (Readout::Lights, [0., 0.], [16., 16.], 164.),
        (Readout::Sky, [1., 0.], [-16., 16.], 202.),
        (Readout::Action, [0.5, 1.], [0., -17.], 320.),
    ] {
        commands.spawn((
            part,
            UiNode {
                anchor,
                pivot: anchor,
                offset,
                size: [width, 34.],
                action: String::new(),
                text: String::new(),
                foreground: if matches!(part, Readout::Lights) {
                    [255, 214, 128, 255]
                } else {
                    [244, 250, 255, 255]
                },
                background: [12, 31, 51, 224],
                font_size: 13.,
                radius: 9.,
                order: -1,
                ..Default::default()
            },
        ));
    }
}
pub(super) fn weather(
    keys: Res<ButtonInput<KeyCode>>,
    menu: Res<MenuState>,
    mut state: ResMut<Passage>,
    mut window: ResMut<WindowScene>,
    mut time: ResMut<Time<Virtual>>,
) {
    // Pause the shared clock so the extracted ocean, cloud drift and day
    // cycle stop too. Do not resume an externally suspended game.
    if menu.is_open() {
        if !time.is_paused() {
            time.pause();
            state.paused = true;
        }
        return;
    }
    if state.paused {
        time.unpause();
        state.paused = false;
    }
    let w = &mut window.settings.weather;
    if keys.just_pressed(KeyCode::KeyT) {
        w.hour = (w.hour + 12.).rem_euclid(24.);
    }
    let dt = time.delta_secs();
    state.period = (state.period + dt).rem_euclid(120.);
    let auto = state.period >= 60.;
    if keys.just_pressed(KeyCode::KeyB) {
        let next = state
            .override_until
            .map_or(state.storm < 0.5, |(storm, _)| !storm);
        state.override_until = Some((next, time.elapsed_secs() + 60.));
    }
    if state
        .override_until
        .is_some_and(|(_, until)| time.elapsed_secs() >= until)
    {
        state.override_until = None;
    }
    let target = if state.override_until.map_or(auto, |(storm, _)| storm) {
        1.
    } else {
        0.
    };
    let rate = dt
        / if state.override_until.is_some() {
            4.
        } else {
            18.
        };
    let delta = (target - state.storm).clamp(-rate, rate);
    state.storm += delta;
    let mix = state.storm * state.storm * (3. - 2. * state.storm);
    w.fog = state.base.fog + (0.018 - state.base.fog) * mix;
    w.coverage = state.base.coverage + (0.94 - state.base.coverage) * mix;
    // Keep wind advection continuous: the renderer multiplies velocity by
    // absolute time, so changing it each tick would teleport the clouds.
}
pub(super) fn hud(
    state: Res<Passage>,
    expedition: Res<Expedition>,
    menu: Res<MenuState>,
    window: Res<WindowScene>,
    time: Res<Time<Virtual>>,
    mut labels: Query<(&Readout, &mut UiNode)>,
) {
    let sky = window.settings.weather;
    let mut hour = sky.hour;
    if sky.day_seconds > 0. {
        hour += 24. * (time.elapsed_secs() % sky.day_seconds) / sky.day_seconds;
    }
    let minutes = ((hour * 60.) as u32) % 1440;
    let forecast = if state.storm > 0.75 {
        "Overcast"
    } else if state.storm > 0.25 {
        "Cloudy"
    } else {
        "Fair"
    };
    for (what, mut ui) in &mut labels {
        ui.visible = !menu.is_open();
        if ui.visible {
            ui.text = match what {
                Readout::Lights => expedition.count(),
                Readout::Action => expedition.message(),
                Readout::Sky => format!(
                    "T   {:02}:{:02}      /      B   {forecast}",
                    minutes / 60,
                    minutes % 60
                ),
            }
        }
    }
}
