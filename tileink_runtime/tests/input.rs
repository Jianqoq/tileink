use bevy_ecs::prelude::*;
use bevy_input::{
    ButtonInput, ButtonState,
    gamepad::*,
    keyboard::{Key, KeyCode, KeyboardInput},
    mouse::{AccumulatedMouseMotion, AccumulatedMouseScroll, MouseButton},
};
use glam::Vec2;
use tileink_runtime::{
    input::{GamePointer, Input},
    playback::Playback,
    studio::Studio,
};

fn down() -> Input {
    Input::Key(KeyboardInput {
        key_code: KeyCode::KeyW,
        logical_key: Key::Character("w".into()),
        text: Some("w".into()),
        state: ButtonState::Pressed,
        repeat: false,
        window: Entity::PLACEHOLDER,
    })
}
#[test]
fn paused_step_neutralizes_controllers() {
    let mut play = Playback::default();
    let mut id = Entity::PLACEHOLDER;
    play.play_with(&Studio::default(), |app| {
        let mut pad = Gamepad::default();
        pad.digital_mut().press(GamepadButton::South);
        pad.analog_mut().set(GamepadAxis::LeftStickX, 1.);
        id = app.world_mut().spawn(pad).id();
    });
    assert!(
        play.world()
            .unwrap()
            .get::<Gamepad>(id)
            .unwrap()
            .pressed(GamepadButton::South)
    );
    play.pause();
    play.step();
    let pad = play.world().unwrap().get::<Gamepad>(id).unwrap();
    assert!(!pad.pressed(GamepadButton::South));
    assert_eq!(pad.left_stick(), Vec2::ZERO);
}
#[test]
fn game_input_edges_motion_and_focus_are_scoped_to_play() {
    let mut play = Playback::default();
    let frame = std::time::Duration::from_millis(17);
    play.play(&Studio::default());
    play.input(down());
    play.input(Input::Button(MouseButton::Left, ButtonState::Pressed));
    play.input(Input::Motion {
        position: Vec2::splat(0.5),
        delta: Vec2::X,
    });
    play.input(Input::Wheel(Vec2::Y));
    play.advance(frame);
    let w = play.world().unwrap();
    assert!(
        w.resource::<ButtonInput<KeyCode>>()
            .just_pressed(KeyCode::KeyW)
    );
    assert!(
        w.resource::<ButtonInput<MouseButton>>()
            .pressed(MouseButton::Left)
    );
    assert_eq!(w.resource::<GamePointer>().0, Some(Vec2::splat(0.5)));
    assert_eq!(w.resource::<AccumulatedMouseMotion>().delta, Vec2::X);
    assert_eq!(w.resource::<AccumulatedMouseScroll>().delta, Vec2::Y);
    play.advance(frame);
    let w = play.world().unwrap();
    assert_eq!(w.resource::<AccumulatedMouseMotion>().delta, Vec2::ZERO);
    assert!(w.resource::<ButtonInput<KeyCode>>().pressed(KeyCode::KeyW));
    assert!(
        !w.resource::<ButtonInput<KeyCode>>()
            .just_pressed(KeyCode::KeyW)
    );
    play.pause();
    play.input(down());
    play.step();
    let w = play.world().unwrap();
    assert!(
        w.resource::<ButtonInput<KeyCode>>()
            .just_released(KeyCode::KeyW)
    );
    assert!(
        w.resource::<ButtonInput<MouseButton>>()
            .just_released(MouseButton::Left)
    );
    assert_eq!(w.resource::<GamePointer>().0, None);
    play.resume();
    play.input(Input::Blur);
    play.input(down());
    play.advance(frame);
    assert!(
        play.world()
            .unwrap()
            .resource::<ButtonInput<KeyCode>>()
            .pressed(KeyCode::KeyW)
    );
    play.input(Input::Blur);
    play.advance(frame);
    play.input(down());
    play.input(Input::Blur);
    play.advance(frame);
    assert!(
        !play
            .world()
            .unwrap()
            .resource::<ButtonInput<KeyCode>>()
            .just_pressed(KeyCode::KeyW)
    );
}

#[test]
fn controller_connect_analog_button_and_disconnect_use_bevy_processing() {
    let mut app = Studio::default().game_app();
    let id = app.world_mut().spawn_empty().id();
    app.world_mut().write_message(GamepadConnectionEvent::new(
        id,
        GamepadConnection::Connected {
            name: "Pad".into(),
            vendor_id: None,
            product_id: None,
        },
    ));
    app.update();
    app.world_mut()
        .write_message(RawGamepadEvent::Axis(RawGamepadAxisChangedEvent::new(
            id,
            GamepadAxis::LeftStickX,
            0.8,
        )));
    app.world_mut()
        .write_message(RawGamepadEvent::Button(RawGamepadButtonChangedEvent::new(
            id,
            GamepadButton::South,
            1.,
        )));
    app.update();
    let pad = app.world().get::<Gamepad>(id).unwrap();
    assert!(pad.left_stick().x > 0.5);
    assert!(pad.pressed(GamepadButton::South));
    app.world_mut().write_message(GamepadConnectionEvent::new(
        id,
        GamepadConnection::Disconnected,
    ));
    app.update();
    assert!(app.world().get::<Gamepad>(id).is_none());
}
