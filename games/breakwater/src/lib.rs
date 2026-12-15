//! A harbour pilot in a 1.7 km square archipelago. All simulation uses
//! Bevy fixed time so pausing Studio also stops navigation and the ferries.
mod island;
mod passage;
mod water;
use bevy_app::{App, FixedUpdate, Plugin, PostUpdate, Startup, Update};
use bevy_ecs::prelude::*;
use bevy_input::{ButtonInput, keyboard::KeyCode};
use bevy_reflect::Reflect;
use bevy_time::{Fixed, Time};
use bevy_transform::components::Transform;
use glam::{Quat, Vec2, Vec3, Vec3Swizzles};
pub use island::Expedition;
pub use passage::Passage;
use tileink_runtime::{camera::Orbit, editor::Components, project::GameProject};

#[derive(Default)]
pub struct Game;
#[derive(Component, Reflect)]
#[reflect(Component)]
pub struct Pilot {
    pub speed: f32,
}
impl Default for Pilot {
    fn default() -> Self {
        Self { speed: 24. }
    }
}
#[derive(Component, Reflect)]
#[reflect(Component)]
pub struct Shore {
    pub radius: f32,
}
impl Default for Shore {
    fn default() -> Self {
        Self { radius: 38. }
    }
}
#[derive(Component, Reflect, Default)]
#[reflect(Component)]
pub struct Ferry {
    pub speed: f32,
}
#[derive(Component, Reflect, Default)]
#[reflect(Component)]
pub struct Arm {
    pub side: f32,
}

impl GameProject for Game {
    fn register(types: &mut Components) -> anyhow::Result<()> {
        types.register::<Pilot>()?;
        types.register::<Shore>()?;
        types.register::<Ferry>()?;
        types.register::<Arm>()
    }
}
impl Plugin for Game {
    fn build(&self, app: &mut App) {
        app.add_plugins(tileink_runtime::quality::GraphicsMenu::for_game(
            "Breakwater",
        ))
        .init_resource::<Helm>()
        .init_resource::<water::WaterFeedback>()
        .init_resource::<Expedition>()
        .init_resource::<Passage>()
        .add_systems(Startup, (init, island::locate, passage::start))
        .add_systems(
            Update,
            island::interact
                .run_if(|menu: Res<tileink_runtime::quality::MenuState>| !menu.is_open()),
        )
        .add_systems(PostUpdate, (passage::weather, passage::hud).chain())
        .add_systems(
            FixedUpdate,
            (
                navigate.run_if(|expedition: Res<Expedition>| !expedition.ashore()),
                island::walk,
                water::bathymetry,
                traffic,
            )
                .chain()
                .run_if(|menu: Res<tileink_runtime::quality::MenuState>| !menu.is_open()),
        );
    }
}
#[derive(Resource, Default)]
pub struct Helm {
    pub yaw: f32,
    pub position: Vec2,
    velocity: f32,
    hull: water::Floatation,
}

pub fn camera(at: Vec3, yaw: f32) -> Orbit {
    Orbit {
        center: at + Vec3::Y * 1.93 + Quat::from_rotation_y(yaw) * Vec3::NEG_Z * 2.7,
        radius: 42.,
        yaw,
        pitch: 0.22,
        distance: 12.8,
    }
}
fn init(
    mut commands: Commands,
    mut helm: ResMut<Helm>,
    pilot: Query<&Transform, With<Pilot>>,
    views: Query<(), With<Orbit>>,
) {
    if let Ok(p) = pilot.single() {
        helm.position = p.translation.xz();
        let dir = p.rotation * Vec3::Z;
        helm.yaw = dir.x.atan2(dir.z);
        if views.is_empty() {
            commands.spawn(camera(p.translation, helm.yaw));
        }
    }
}
/// A fixed step travels at most a metre. Project the hull out of the
/// shallow-water ring and retain the tangential part of its displacement.
fn coast(point: Vec2, center: Vec2, radius: f32) -> Vec2 {
    let r = radius.max(0.) + 1.6;
    let delta = point - center;
    if delta.length_squared() < r * r {
        center + delta.try_normalize().unwrap_or(Vec2::Y) * r
    } else {
        point
    }
}
fn navigate(
    time: Res<Time<Fixed>>,
    keys: Res<ButtonInput<KeyCode>>,
    mut helm: ResMut<Helm>,
    mut pilot: Query<(&mut Transform, &Pilot)>,
    shores: Query<(&Transform, &Shore), Without<Pilot>>,
    mut cameras: Query<&mut Orbit>,
    (feedback, mut window): (
        Res<water::WaterFeedback>,
        ResMut<tileink_runtime::bevy_tileink::WindowScene>,
    ),
) {
    let Ok((mut ship, pilot)) = pilot.single_mut() else {
        return;
    };
    let axis = |a, b| (keys.pressed(a) as i32 - keys.pressed(b) as i32) as f32;
    let dt = time.delta_secs();
    let turn = axis(KeyCode::KeyA, KeyCode::KeyD);
    helm.yaw += turn * dt * 1.5;
    let heading = Quat::from_rotation_y(helm.yaw);
    let requested = axis(KeyCode::KeyW, KeyCode::KeyS) * pilot.speed.clamp(0., 60.);
    helm.velocity += (requested - helm.velocity).clamp(-24. * dt, 24. * dt);
    let mut at = helm.position - (heading * Vec3::Z).xz() * helm.velocity * dt;
    for (pos, shore) in &shores {
        at = coast(at, pos.translation.xz(), shore.radius);
    }
    let previous = helm.position;
    helm.position = at.clamp(Vec2::splat(-850.), Vec2::splat(850.));
    let stern = (heading * Vec3::Z).xz();
    window.settings.ocean.wakes[0] = tileink::scene3d::pbr::Wake {
        stern: (helm.position + stern * 2.4).to_array(),
        velocity: ((helm.position - previous) / dt.max(f32::EPSILON)).to_array(),
    };
    ship.translation = Vec3::new(helm.position.x, 0., helm.position.y);
    ship.rotation = heading;
    helm.hull
        .step(*feedback, &mut window.settings.ocean, &mut ship, turn, dt);
    for mut view in &mut cameras {
        let pose = camera(ship.translation, helm.yaw);
        *view = pose;
    }
}
fn traffic(
    time: Res<Time<Fixed>>,
    helm: Res<Helm>,
    mut ferries: Query<(&mut Transform, &Ferry)>,
    mut arms: Query<(&mut Transform, &Arm), Without<Ferry>>,
) {
    for (mut pose, boat) in &mut ferries {
        pose.translation.x =
            (pose.translation.x + boat.speed * time.delta_secs() + 850.).rem_euclid(1700.) - 850.;
        pose.translation.y = (time.elapsed_secs() * 2. + pose.translation.z).sin() * 0.12;
    }
    for (mut pose, arm) in &mut arms {
        pose.rotation = Quat::from_rotation_x(
            0.64 + arm.side * 0.12 * (time.elapsed_secs() * 3.).sin() + helm.velocity * 0.007,
        );
    }
}
#[test]
fn shore_contact_handles_spawn_at_center_and_open_water() {
    let center = Vec2::new(2., 3.);
    assert_eq!(coast(center, center, 38.), center + Vec2::Y * 39.6);
    assert_eq!(coast(Vec2::splat(200.), center, 38.), Vec2::splat(200.));
    assert!((coast(Vec2::ZERO, center, 38.).distance(center) - 39.6).abs() < 1e-4);
}
