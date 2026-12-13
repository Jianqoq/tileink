//! Only the focused Game canvas receives keyboard events. Physical key codes
//! drive controls even when the active keyboard layout produces different text.
use crate::panel::Panel;
use gfx_ui::{
    build::{BuildContext, Widget},
    elements::CanvasView,
    input as ui,
};
use glam::Vec2;
use tileink_runtime::{
    bevy_input::{
        ButtonState,
        keyboard::{Key, KeyCode, KeyboardInput, NativeKey, NativeKeyCode},
        mouse::MouseButton,
    },
    input::Input,
    playback::Mode,
};

fn keyboard(k: &ui::KeyInput) -> KeyboardInput {
    macro_rules! physical {
        ($($id:ident),*)=>{match k.physical_key{
            $(ui::PhysicalKey::Code(ui::KeyCode::$id)=>KeyCode::$id,)*
            ui::PhysicalKey::Unidentified(native)=>KeyCode::Unidentified(match native {
                ui::NativeKeyCode::Windows(v)=>NativeKeyCode::Windows(v),
                ui::NativeKeyCode::MacOS(v)=>NativeKeyCode::MacOS(v),
                ui::NativeKeyCode::Xkb(v)=>NativeKeyCode::Xkb(v),
                _=>NativeKeyCode::Unidentified,
            }),
            _=>KeyCode::Unidentified(NativeKeyCode::Unidentified),
        }}
    }
    macro_rules! logical {
        ($($id:ident),*)=>{match &k.logical_key{
            $(ui::Key::Named(ui::NamedKey::$id)=>Key::$id,)*
            ui::Key::Dead(v)=>Key::Dead(*v),
            ui::Key::Character(text)=>Key::Character(text.as_str().into()),
            _=>Key::Unidentified(NativeKey::Unidentified),
        }}
    }
    KeyboardInput {
        key_code: physical!(
            Backquote,
            Backslash,
            BracketLeft,
            BracketRight,
            Comma,
            Digit0,
            Digit1,
            Digit2,
            Digit3,
            Digit4,
            Digit5,
            Digit6,
            Digit7,
            Digit8,
            Digit9,
            Equal,
            IntlBackslash,
            IntlRo,
            IntlYen,
            KeyA,
            KeyB,
            KeyC,
            KeyD,
            KeyE,
            KeyF,
            KeyG,
            KeyH,
            KeyI,
            KeyJ,
            KeyK,
            KeyL,
            KeyM,
            KeyN,
            KeyO,
            KeyP,
            KeyQ,
            KeyR,
            KeyS,
            KeyT,
            KeyU,
            KeyV,
            KeyW,
            KeyX,
            KeyY,
            KeyZ,
            Minus,
            Period,
            Quote,
            Semicolon,
            Slash,
            AltLeft,
            AltRight,
            Backspace,
            CapsLock,
            ContextMenu,
            ControlLeft,
            ControlRight,
            Enter,
            SuperLeft,
            SuperRight,
            ShiftLeft,
            ShiftRight,
            Space,
            Tab,
            Delete,
            End,
            Home,
            Insert,
            PageDown,
            PageUp,
            ArrowDown,
            ArrowLeft,
            ArrowRight,
            ArrowUp,
            Escape,
            Pause,
            PrintScreen,
            ScrollLock,
            NumLock,
            Numpad0,
            Numpad1,
            Numpad2,
            Numpad3,
            Numpad4,
            Numpad5,
            Numpad6,
            Numpad7,
            Numpad8,
            Numpad9,
            NumpadAdd,
            NumpadComma,
            NumpadDecimal,
            NumpadDivide,
            NumpadEnter,
            NumpadEqual,
            NumpadMultiply,
            NumpadSubtract,
            F1,
            F2,
            F3,
            F4,
            F5,
            F6,
            F7,
            F8,
            F9,
            F10,
            F11,
            F12,
            F13,
            F14,
            F15,
            F16,
            F17,
            F18,
            F19,
            F20,
            F21,
            F22,
            F23,
            F24
        ),
        logical_key: logical!(
            Alt,
            AltGraph,
            CapsLock,
            Control,
            Fn,
            FnLock,
            NumLock,
            ScrollLock,
            Shift,
            Super,
            Enter,
            Tab,
            Space,
            ArrowDown,
            ArrowLeft,
            ArrowRight,
            ArrowUp,
            End,
            Home,
            PageDown,
            PageUp,
            Backspace,
            Clear,
            Copy,
            Cut,
            Delete,
            Insert,
            Paste,
            Redo,
            Undo,
            Escape,
            ContextMenu,
            Pause,
            PrintScreen,
            F1,
            F2,
            F3,
            F4,
            F5,
            F6,
            F7,
            F8,
            F9,
            F10,
            F11,
            F12,
            F13,
            F14,
            F15,
            F16,
            F17,
            F18,
            F19,
            F20,
            F21,
            F22,
            F23,
            F24
        ),
        state: if k.state.is_pressed() {
            ButtonState::Pressed
        } else {
            ButtonState::Released
        },
        text: k.text.as_deref().map(Into::into),
        repeat: k.repeat,
        window: bevy_ecs::entity::Entity::PLACEHOLDER,
    }
}
#[test]
fn stationary_press_sets_pointer_relative_to_game_canvas() {
    assert_eq!(
        position((128., 192.), (28., 32.), (200., 200.)),
        Some(Vec2::new(0.5, 0.8))
    );
    assert_eq!(position((1., 1.), (0., 0.), (0., 10.)), None);
}

fn position(
    (x, y): (f32, f32),
    (left, top): (f32, f32),
    (width, height): (f32, f32),
) -> Option<Vec2> {
    (width > 0. && height > 0.).then(|| Vec2::new((x - left) / width, (y - top) / height))
}
pub fn bind(view: &mut CanvasView, ctx: &mut BuildContext, p: &Panel) {
    view.interaction_handle().set_focus_target(true);
    let keys = p.transport.clone();
    view.on_keyboard_input(ctx, move |e, _| {
        keys.game.borrow_mut().input(Input::Key(keyboard(&e.event)));
        Ok(())
    });
    let focus = p.transport.clone();
    view.on_focused(ctx, move |_| {
        focus.game.borrow_mut().input(Input::Focus);
        Ok(())
    });
    let blur = p.transport.clone();
    view.on_blurred(ctx, move |_| {
        blur.game.borrow_mut().input(Input::Blur);
        Ok(())
    });
    let mouse = p.transport.clone();
    view.on_mouse_move(ctx, move |e| {
        if mouse.mode() != Mode::Playing {
            return Ok(());
        }
        let id = e.event.id;
        if let Some(origin) = e.global_pos(id)
            && let Some(position) = position((e.event.x, e.event.y), origin, e.size(id)?)
        {
            mouse.game.borrow_mut().input(Input::Motion {
                position,
                delta: Vec2::new(e.event.movement_x, e.event.movement_y),
            });
        }
        Ok(())
    });
    let leave = p.transport.clone();
    view.on_hovered_out(ctx, move |_| {
        leave.game.borrow_mut().input(Input::Leave);
        Ok(())
    });
    let wheel = p.transport.clone();
    view.on_wheel(ctx, move |e| {
        if wheel.mode() == Mode::Playing {
            let (x, y) = e.remaining_delta();
            e.consume_delta(x, y);
            wheel.game.borrow_mut().input(Input::Wheel(Vec2::new(x, y)));
        }
        Ok(())
    });
    for (button, code) in [
        (ui::MouseButton::Left, MouseButton::Left),
        (ui::MouseButton::Middle, MouseButton::Middle),
        (ui::MouseButton::Right, MouseButton::Right),
        (ui::MouseButton::Back, MouseButton::Back),
        (ui::MouseButton::Forward, MouseButton::Forward),
    ] {
        let press = p.transport.clone();
        view.on_mouse_down(ctx, button, move |e| {
            if press.mode() == Mode::Playing {
                e.request_focus(e.event.id);
                if let Some(origin) = e.global_pos(e.event.id)
                    && let Some(position) =
                        position((e.event.x, e.event.y), origin, e.size(e.event.id)?)
                {
                    press.game.borrow_mut().input(Input::Motion {
                        position,
                        delta: Vec2::ZERO,
                    });
                }
                press
                    .game
                    .borrow_mut()
                    .input(Input::Button(code, ButtonState::Pressed));
            }
            Ok(())
        });
        let release = p.transport.clone();
        view.on_mouse_up(ctx, button, move |_| {
            release
                .game
                .borrow_mut()
                .input(Input::Button(code, ButtonState::Released));
            Ok(())
        });
    }
}

#[test]
fn physical_position_is_independent_of_layout() {
    let k = ui::KeyInput::pressed(ui::Key::Character("z".into()))
        .with_physical_key(ui::PhysicalKey::Code(ui::KeyCode::KeyW));
    assert_eq!(keyboard(&k).key_code, KeyCode::KeyW);
    assert_eq!(keyboard(&k).logical_key, Key::Character("z".into()));
    assert_eq!(keyboard(&k.released_version()).state, ButtonState::Released);
}
