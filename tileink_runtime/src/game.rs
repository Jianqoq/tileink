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
    /// A manually driven game, ready for App::update. Building the simulation
    /// finishes the plugins but never runs Startup or advances the 60 Hz clock.
    pub fn game_app(&self) -> App {
        self.game_app_with(|_| {})
    }

    /// Add host plugins before finalization. App::update bypasses the runner
    /// that normally finishes plugins such as Avian and installs their resources.
    pub fn game_app_with(&self, configure: impl FnOnce(&mut App)) -> App {
        let mut app = self.build_game();
        configure(&mut app);
        app.finish();
        app.cleanup();
        app
    }

    // The desktop runner owns finalization after adding its window plugins.
    fn build_game(&self) -> App {
        let mut scene = Scene::empty(self.scene.catalog().clone());
        scene.restore(&self.scene.snapshot());
        scene
            .app
            .add_plugins((
                bevy_app::TaskPoolPlugin::default(),
                bevy_asset::AssetPlugin::default(),
                TimePlugin,
                bevy_animation::AnimationPlugin,
                bevy_input::InputPlugin,
                bevy_gilrs::GilrsPlugin,
            ))
            .init_resource::<crate::input::GamePointer>()
            .init_resource::<crate::input::Edges>()
            .add_systems(
                bevy_app::PreUpdate,
                (crate::input::interact, crate::editor::ui::builtins)
                    .chain()
                    .after(bevy_input::InputSystems),
            )
            .insert_resource(Time::<Fixed>::from_hz(60.))
            .add_systems(FixedUpdate, (spin, particle_clock));
        // Scene::empty also serves offscreen editing without AssetServer.
        // Register ownership after AssetPlugin but before allocating game handles.
        bevy_asset::AssetApp::init_asset::<SharedModel>(&mut scene.app);
        crate::physics::install(&mut scene.app);
        crate::timeline::install(&mut scene.app);
        crate::navigation::install(&mut scene.app, self);
        crate::animation::bind(&mut scene, &self.model);
        crate::animation::install_scrub(&mut scene.app);
        let mut app = scene.app;
        let world = app.world_mut();
        world.resource_mut::<bevy_tileink::RenderFrame>().baked = self.baked().cloned();
        if let Some(camera) = self.game_view.camera {
            world.spawn(camera);
        }
        let model = world
            .resource_mut::<Assets<SharedModel>>()
            .add(self.model.clone());
        crate::library::track(world, self, model.clone());
        world.insert_resource(WindowScene {
            model,
            settings: self.game_settings(),
            lights: self.lights.clone(),
            color_set: self.color_set,
            variant: self.variant,
        });
        if let Some(map) = self.environment_map.clone() {
            world.insert_non_send(Environment(map));
        }
        let root = app.world().resource::<WindowScene>().model.clone();
        crate::editor::partition::install(&mut app, self, root);
        if let Some(install) = self.scene.catalog().install {
            install(&mut app);
        }
        app
    }
}

/// Run the same project systems and scene as Play, without loading any editor UI.
#[cfg(feature = "desktop")]
pub fn run(mut studio: Studio, title: String, smoke: bool) -> anyhow::Result<bevy_app::AppExit> {
    use bevy_app::{AppExit, Update};
    use bevy_tileink::{desktop::DesktopPlugin, window::Presented};
    studio.prepare_view([960, 640]);
    let mut app = studio.build_game();
    crate::library::watch_game(&mut app, studio)?;
    app.add_systems(
        bevy_app::PreUpdate,
        crate::input::desktop_pointer.before(crate::input::interact),
    );
    app.add_plugins(DesktopPlugin {
        title,
        validation: smoke,
    });
    if smoke {
        app.add_systems(
            Update,
            |stats: Res<Presented>, mut exit: MessageWriter<AppExit>, mut tries: Local<u32>| {
                *tries += 1;
                if stats.frames >= 8 {
                    println!("Game rendered {} frames · {}", stats.frames, stats.stats);
                    exit.write(AppExit::Success);
                } else if *tries > 120 {
                    panic!("no game frame was presented");
                }
            },
        );
    }
    Ok(app.run())
}
fn particle_clock(time: Res<Time<Fixed>>, mut emitters: Query<&mut bevy_tileink::ParticleEmitter>) {
    for mut p in &mut emitters {
        if p.enabled {
            p.seconds += time.delta_secs();
        }
    }
}
