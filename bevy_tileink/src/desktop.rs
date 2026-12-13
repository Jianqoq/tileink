//! Minimal desktop host. Games that already configure Bevy's WindowPlugin
//! and WinitPlugin can add TileinkWindowPlugin directly instead.
use crate::window::TileinkWindowPlugin;
use bevy_app::{App, Plugin};
use bevy_window::{Window, WindowPlugin};
pub struct DesktopPlugin {
    pub title: String,
    pub validation: bool,
}
impl Plugin for DesktopPlugin {
    fn build(&self, app: &mut App) {
        if !app.is_plugin_added::<bevy_time::TimePlugin>() {
            app.add_plugins(bevy_time::TimePlugin);
        }
        if !app.is_plugin_added::<bevy_input::InputPlugin>() {
            app.add_plugins(bevy_input::InputPlugin);
        }
        app.init_resource::<bevy_input_focus::InputFocus>()
            .add_plugins((
                bevy_a11y::AccessibilityPlugin,
                WindowPlugin {
                    primary_window: Some(Window {
                        title: self.title.clone(),
                        resolution: (960, 640).into(),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                bevy_winit::WinitPlugin::default(),
                TileinkWindowPlugin {
                    validation: self.validation,
                },
            ));
    }
}
