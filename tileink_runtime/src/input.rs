//! Winit and the embedded viewport feed Bevy's normal InputPlugin. Buffer
//! until the next update so a blur can cancel an unconsumed press or motion.
use bevy_ecs::prelude::*;
use bevy_input::{
    ButtonInput, ButtonState,
    keyboard::{KeyCode, KeyboardInput},
    mouse::{MouseButton, MouseButtonInput, MouseMotion, MouseScrollUnit, MouseWheel},
    touch::TouchPhase,
};
use glam::Vec2;

/// Normalized top-left origin. Independent of supersampling and host DPI.
#[derive(Resource, Default)]
pub struct GamePointer(pub Option<Vec2>);

#[cfg(feature = "desktop")]
pub(crate) fn desktop_pointer(
    windows: Query<&bevy_window::Window, With<bevy_window::PrimaryWindow>>,
    mut pointer: ResMut<GamePointer>,
) {
    pointer.0 = windows
        .single()
        .ok()
        .filter(|w| w.focused && w.width() > 0. && w.height() > 0.)
        .and_then(|w| {
            w.cursor_position()
                .map(|p| p / Vec2::new(w.width(), w.height()))
        });
}

/// Translate button edges after Bevy input updates. Capture is cancelled on
/// focus loss, including when a release arrives after the game resumes.
pub(crate) fn interact(
    pointer: Res<GamePointer>,
    mut events: MessageReader<MouseButtonInput>,
    mut frame: ResMut<bevy_tileink::ui::UiFrame>,
    mut actions: MessageWriter<bevy_tileink::ui::UiClick>,
) {
    frame.hover(pointer.0);
    for event in events.read() {
        if event.button == MouseButton::Left
            && let Some(action) = frame.button(event.state == ButtonState::Pressed)
        {
            actions.write(action);
        }
    }
}

pub enum Input {
    Key(KeyboardInput),
    Button(MouseButton, ButtonState),
    Motion { position: Vec2, delta: Vec2 },
    Wheel(Vec2),
    Leave,
    Blur,
    Focus,
}

/// gilrs polls independently of the host widget. Gate the processed Bevy
/// controller state before game systems see it, including single steps.
#[derive(Resource)]
pub(crate) struct Capture(pub bool);
pub(crate) fn gate_controllers(
    capture: Res<Capture>,
    mut pads: Query<&mut bevy_input::gamepad::Gamepad>,
) {
    if capture.0 {
        return;
    }
    for mut pad in &mut pads {
        pad.digital_mut().release_all();
        for axis in pad.get_analog_axes().copied().collect::<Vec<_>>() {
            pad.analog_mut().set(axis, 0.);
        }
    }
}
#[derive(Default)]
pub(crate) struct PreviewInput {
    pending: Vec<Input>,
    held: std::collections::HashMap<KeyCode, KeyboardInput>,
    window: Option<Entity>,
}
impl PreviewInput {
    pub fn push(&mut self, event: Input, w: &mut World) {
        if matches!(event, Input::Focus) {
            w.resource_mut::<Capture>().0 = true;
        } else if matches!(event, Input::Blur) {
            self.blur(w)
        } else {
            self.pending.push(event)
        }
    }
    pub fn blur(&mut self, w: &mut World) {
        self.pending.clear();
        w.resource_mut::<Capture>().0 = false;
        w.resource_mut::<GamePointer>().0 = None;
        w.resource_mut::<bevy_tileink::ui::UiFrame>().cancel();
        // InputPlugin processes KeyboardFocusLost after every key in a frame.
        // Ordered releases let a new press survive an immediate refocus.
        for k in self.held.values() {
            let mut up = k.clone();
            up.state = ButtonState::Released;
            up.text = None;
            up.repeat = false;
            self.pending.push(Input::Key(up));
        }
        let buttons = w
            .resource::<ButtonInput<MouseButton>>()
            .get_pressed()
            .copied()
            .collect::<Vec<_>>();
        for b in buttons {
            self.pending.push(Input::Button(b, ButtonState::Released));
        }
    }
    pub fn flush(&mut self, w: &mut World) {
        if self.pending.is_empty() {
            return;
        }
        let window = *self.window.get_or_insert_with(|| w.spawn_empty().id());
        for event in self.pending.drain(..) {
            match event {
                Input::Key(mut k) => {
                    k.window = window;
                    if k.state == ButtonState::Pressed {
                        self.held.entry(k.key_code).or_insert_with(|| k.clone());
                    } else if let Some(down) = self.held.remove(&k.key_code) {
                        k.logical_key = down.logical_key;
                    }
                    w.write_message(k);
                }
                Input::Button(button, state) => {
                    w.write_message(MouseButtonInput {
                        button,
                        state,
                        window,
                    });
                }
                Input::Motion { position, delta } => {
                    w.resource_mut::<GamePointer>().0 = Some(position);
                    if delta != Vec2::ZERO {
                        w.write_message(MouseMotion { delta });
                    }
                }
                Input::Wheel(delta) => {
                    w.write_message(MouseWheel {
                        unit: MouseScrollUnit::Pixel,
                        x: delta.x,
                        y: delta.y,
                        phase: TouchPhase::Moved,
                        window,
                    });
                }
                Input::Leave => w.resource_mut::<GamePointer>().0 = None,
                Input::Focus | Input::Blur => unreachable!("handled when queued"),
            }
        }
    }
}
