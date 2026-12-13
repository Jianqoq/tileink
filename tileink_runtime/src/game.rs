//! Create a fresh game World from the live document, including unsaved
//! component values. The editor, a headless test and Winit use this entry point.
use crate::{asset::SharedModel, editor::Scene, studio::Studio};
use bevy_app::{App, FixedUpdate};
use bevy_asset::Assets;
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use bevy_tileink::{Environment, WindowScene};
use bevy_time::{Fixed, Time, TimePlugin};
use bevy_transform::components::Transform;

/// A small, serializable example of user game logic. Add this component in
/// the Inspector to rotate any entity about its own vertical axis.
#[derive(Component, Reflect)]
#[reflect(Component)]
pub struct Spin {
    pub degrees_per_second: f32,
}
impl Default for Spin {
    fn default() -> Self {
        Self {
            degrees_per_second: 36.,
        }
    }
}
fn spin(clock: Res<Time<Fixed>>, mut objects: Query<(&Spin, &mut Transform)>) {
    for (speed, mut pose) in &mut objects {
        pose.rotate_local_y(speed.degrees_per_second.to_radians() * clock.delta_secs());
        pose.rotation = pose.rotation.normalize();
    }
}
impl Studio {
    /// Add game-specific plugins or systems before the first update. The
    /// simulation runs fixed time at 60 Hz. Building it never advances time.
    pub fn game_app(&self) -> App {
        let mut scene = Scene::empty(self.scene.catalog().clone());
        scene.restore(&self.scene.snapshot());
        let mut app = scene.app;
        app.add_plugins(TimePlugin)
            .insert_resource(Time::<Fixed>::from_hz(60.))
            .add_systems(FixedUpdate, spin);
        let world = app.world_mut();
        world.spawn(self.camera);
        let model = world
            .resource_mut::<Assets<SharedModel>>()
            .add(self.model.clone());
        world.insert_resource(WindowScene {
            model,
            settings: self.settings,
            lights: self.lights.clone(),
            color_set: self.color_set,
            variant: self.variant,
        });
        if let Some(map) = self.environment_map.clone() {
            world.insert_non_send(Environment(map));
        }
        app
    }
}
