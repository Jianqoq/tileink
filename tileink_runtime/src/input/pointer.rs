//! Bevy separates cursor and button events into different queues. Record the
//! position at each edge before they split. A fast drag can begin and end
//! within a single simulation tick without either position reaching a frame.
use super::*;
use bevy_tileink::ui::{UiClick, UiFrame};

#[derive(Resource, Default)]
pub(crate) struct Edges(Vec<Option<(Option<Vec2>, bool)>>);
impl Edges {
    pub(super) fn button(&mut self, position: Option<Vec2>, state: ButtonState) {
        self.0.push(Some((position, state == ButtonState::Pressed)));
    }
    pub(super) fn leave(&mut self) {
        self.0.push(None);
    }
}
#[cfg(feature = "desktop")]
pub(crate) fn desktop_pointer(
    windows: Query<(Entity, &bevy_window::Window), With<bevy_window::PrimaryWindow>>,
    mut pointer: ResMut<GamePointer>,
    mut events: MessageReader<bevy_window::WindowEvent>,
    mut edges: ResMut<Edges>,
) {
    use bevy_window::WindowEvent;
    let Ok((id, w)) = windows.single() else {
        pointer.0 = None;
        edges.leave();
        events.clear();
        return;
    };
    let size = Vec2::new(w.width(), w.height());
    let normalize = |p: Vec2| (size.min_element() > 0.).then(|| p / size);
    let mut position = pointer.0;
    for event in events.read() {
        match event {
            WindowEvent::CursorMoved(e) if e.window == id => position = normalize(e.position),
            WindowEvent::CursorLeft(e) if e.window == id => {
                position = None;
                edges.leave();
            }
            WindowEvent::WindowFocused(e) if e.window == id && !e.focused => {
                position = None;
                edges.leave();
            }
            WindowEvent::MouseButtonInput(e) if e.window == id && e.button == MouseButton::Left => {
                edges.button(position, e.state);
            }
            _ => (),
        }
    }
    pointer.0 = w
        .focused
        .then(|| w.cursor_position())
        .flatten()
        .and_then(normalize);
}
pub(crate) fn interact(
    pointer: Res<GamePointer>,
    mut edges: ResMut<Edges>,
    mut frame: ResMut<UiFrame>,
    mut actions: MessageWriter<UiClick>,
) {
    for edge in edges.0.drain(..) {
        if let Some((position, pressed)) = edge {
            frame.hover(position);
            if let Some(click) = frame.button(pressed) {
                actions.write(click);
            }
        } else {
            frame.cancel();
        }
    }
    frame.hover(pointer.0);
}

#[cfg(all(test, feature = "desktop"))]
#[test]
fn desktop_events_preserve_edge_positions_and_cancel_on_focus_loss() {
    use bevy_window::{CursorMoved, PrimaryWindow, Window, WindowEvent, WindowFocused};
    let mut app = bevy_app::App::new();
    app.init_resource::<GamePointer>()
        .init_resource::<Edges>()
        .add_message::<WindowEvent>()
        .add_systems(bevy_app::Update, desktop_pointer);
    let w = Window::default();
    let size = Vec2::new(w.width(), w.height());
    let window = app.world_mut().spawn((w, PrimaryWindow)).id();
    let cursor = |x| {
        WindowEvent::CursorMoved(CursorMoved {
            window,
            position: size * Vec2::splat(x),
            delta: None,
        })
    };
    let button = |state| {
        WindowEvent::MouseButtonInput(MouseButtonInput {
            window,
            button: MouseButton::Left,
            state,
        })
    };
    for e in [
        cursor(0.25),
        button(ButtonState::Pressed),
        WindowEvent::WindowFocused(WindowFocused {
            window,
            focused: false,
        }),
        cursor(0.5),
        button(ButtonState::Released),
    ] {
        app.world_mut().write_message(e);
    }
    app.update();
    assert_eq!(
        app.world().resource::<Edges>().0,
        vec![
            Some((Some(Vec2::splat(0.25)), true)),
            None,
            Some((Some(Vec2::splat(0.5)), false))
        ]
    );
}
