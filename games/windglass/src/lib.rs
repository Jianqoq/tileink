//! Windglass. The project owns game rules, while Studio owns the authored
//! terrain, character hierarchy, IK chains, stride tracks and emitter curves.
use bevy_app::{App, FixedUpdate, Plugin, PreUpdate, Startup, Update};
use bevy_ecs::prelude::*;
use bevy_input::{
    ButtonInput, InputSystems,
    keyboard::KeyCode as Key,
    mouse::{AccumulatedMouseMotion, AccumulatedMouseScroll, MouseButton},
};
use bevy_reflect::Reflect;
use bevy_time::{Fixed, Time};
use bevy_transform::components::Transform;
use glam::{Quat, Vec2, Vec3, Vec3Swizzles};
use tileink_runtime::{
    bevy_tileink::{ParticleEmitter, SceneObject},
    camera::Orbit,
    editor::Components,
    navigation::{Disc, Navigation, Obstacle, Walker},
    project::GameProject,
    timeline::Player,
};
mod hud;

#[derive(Default)]
pub struct Game;
#[derive(Component, Reflect)]
#[reflect(Component)]
pub struct Courier {
    pub speed: f32,
}
impl Default for Courier {
    fn default() -> Self {
        Self { speed: 5.6 }
    }
}
/// Station zero is the quest giver. Other ids are persistent across scene reordering.
#[derive(Component, Default, Reflect)]
#[reflect(Component)]
pub struct Station {
    pub id: u32,
}
impl GameProject for Game {
    fn register(types: &mut Components) -> anyhow::Result<()> {
        types.register::<Courier>()?;
        types.register::<Station>()
    }
}
impl Plugin for Game {
    fn build(&self, app: &mut App) {
        app.init_resource::<Journey>()
            .init_resource::<Controls>()
            .init_resource::<Barriers>()
            .add_systems(Startup, start)
            .add_systems(PreUpdate, controls.after(InputSystems))
            .add_systems(FixedUpdate, (barriers, travel, interact, follow).chain())
            .add_systems(Update, hud::update);
    }
}
pub fn camera(at: Vec3) -> Orbit {
    Orbit {
        center: at + Vec3::Y * 1.39 - Vec3::Z * 1.4,
        radius: 3.5,
        yaw: 0.,
        pitch: 0.164,
        distance: 7.9,
    }
}

#[derive(Default, Resource)]
struct Controls {
    axis: Vec2,
    run: bool,
    jump: bool,
    interact: bool,
    restart: bool,
}
#[derive(Default, Copy, Clone, Debug, PartialEq, Eq)]
pub enum Stage {
    #[default]
    Meet,
    Explore,
    Return,
    Complete,
}
#[derive(Resource, Default)]
pub struct Journey {
    pub stage: Stage,
    pub lit: [bool; 3],
    pub position: Vec3,
    pub nearby: Option<usize>,
    start: Vec3,
    vertical: f32,
    stride: f32,
    grounded: bool,
    reset: bool,
    stations: [Option<Vec2>; 4],
    message: Option<(&'static str, f32)>,
}
impl Journey {
    pub fn count(&self) -> usize {
        self.lit.iter().filter(|v| **v).count()
    }
    fn talk(&mut self, id: usize) {
        use Stage::*;
        let message = match (self.stage, id) {
            (Meet, 0) => {
                self.stage = Explore;
                "Mira   /   Find the three bells. Listen for the wind."
            }
            (Meet, _) => "Speak to Mira at the wayhouse first.",
            (Explore, 0) => "Mira   /   Follow the golden lights on your map.",
            (Explore, 1..=3) if !self.lit[id - 1] => {
                self.lit[id - 1] = true;
                if self.count() == 3 {
                    self.stage = Return;
                    "The valley sings again. Return to Mira."
                } else {
                    [
                        "North bell awakened",
                        "West bell awakened",
                        "East bell awakened",
                    ][id - 1]
                }
            }
            (Return, 0) => {
                self.stage = Complete;
                "Mira   /   The pass is open again. Thank you, courier."
            }
            (Complete, _) => return,
            _ => "This bell is already ringing.",
        };
        self.message = Some((message, 3.2));
    }
}
fn start(
    mut commands: Commands,
    mut journey: ResMut<Journey>,
    player: Query<&Transform, With<Courier>>,
    views: Query<(), With<Orbit>>,
) {
    if let Ok(p) = player.single() {
        journey.start = p.translation;
        journey.position = p.translation;
        journey.grounded = true;
        if views.is_empty() {
            commands.spawn(camera(p.translation));
        }
    }
}
fn controls(
    keys: Res<ButtonInput<Key>>,
    buttons: Res<ButtonInput<MouseButton>>,
    motion: Res<AccumulatedMouseMotion>,
    wheel: Res<AccumulatedMouseScroll>,
    mut input: ResMut<Controls>,
    mut views: Query<&mut Orbit>,
) {
    let axis = |a, b| (keys.pressed(a) as i8 - keys.pressed(b) as i8) as f32;
    input.axis =
        Vec2::new(axis(Key::KeyD, Key::KeyA), axis(Key::KeyS, Key::KeyW)).clamp_length_max(1.);
    input.run = keys.pressed(Key::ShiftLeft) || keys.pressed(Key::ShiftRight);
    // A press may arrive on a frame with no fixed tick. Consume it once in the simulation.
    input.jump |= keys.just_pressed(Key::Space);
    input.interact |= keys.just_pressed(Key::KeyE);
    input.restart |= keys.just_pressed(Key::KeyR);
    if let Ok(mut v) = views.single_mut() {
        if buttons.pressed(MouseButton::Right) {
            v.rotate(motion.delta * 0.62);
        }
        v.pitch = v.pitch.clamp(0.06, 1.);
        v.zoom(wheel.delta.y);
        v.distance = v.distance.clamp(4., 10.);
        if keys.just_pressed(Key::KeyC) {
            v.yaw = 0.;
            v.pitch = 0.164;
        }
    }
}
#[derive(Resource, Default)]
struct Barriers(Vec<Disc>);
fn barriers(mut barriers: ResMut<Barriers>, obstacles: Query<(&Transform, &Obstacle)>) {
    barriers.0.clear();
    barriers.0.extend(obstacles.iter().map(|(t, o)| Disc {
        center: t.translation.xz(),
        radius: o.radius,
    }));
}
fn travel(
    time: Res<Time<Fixed>>,
    mut journey: ResMut<Journey>,
    mut input: ResMut<Controls>,
    mut player: Query<(&Courier, &mut Transform)>,
    mut views: Query<&mut Orbit>,
    nav: Res<Navigation>,
    barriers: Res<Barriers>,
) {
    let (Ok((cfg, mut pose)), Ok(mut v), Some(mesh)) = (
        player.single_mut(),
        views.single_mut(),
        nav.0.values().next(),
    ) else {
        return;
    };
    journey.reset = std::mem::take(&mut input.restart);
    if journey.reset {
        let start = journey.start;
        *journey = Journey {
            start,
            position: start,
            grounded: true,
            reset: true,
            ..Default::default()
        };
        *v = camera(start);
        pose.translation = start;
        pose.rotation = Quat::IDENTITY;
        input.interact = false;
    }
    let dt = time.delta_secs();
    let rotation = Quat::from_rotation_y(v.yaw);
    let dir = rotation * Vec3::new(input.axis.x, 0., input.axis.y);
    let delta = dir.xz() * dt * cfg.speed.clamp(1., 12.) * if input.run { 1.72 } else { 1. };
    let old = pose.translation.xz();
    let mut next = old;
    for step in [delta, Vec2::new(delta.x, 0.), Vec2::new(0., delta.y)] {
        if step != Vec2::ZERO && mesh.clear(old, old + step, &barriers.0) {
            next = old + step;
            break;
        }
    }
    if std::mem::take(&mut input.jump) && journey.grounded {
        journey.vertical = 6.7;
        journey.grounded = false;
    }
    let Some(mut at) = mesh.ground(next) else {
        return;
    };
    if !journey.grounded {
        journey.vertical -= 17. * dt;
        let y = pose.translation.y + journey.vertical * dt;
        journey.grounded = y <= at.y;
        at.y = at.y.max(y);
    }
    let moving = next != old;
    if moving {
        let goal = Quat::from_rotation_y((-dir.x).atan2(-dir.z));
        pose.rotation = pose.rotation.slerp(goal, 1. - (-16. * dt).exp());
    }
    let stride = if !moving {
        0.
    } else if input.run {
        1.
    } else {
        0.72
    };
    journey.stride += (stride - journey.stride) * (dt * 14.).min(1.);
    pose.translation = at;
    journey.position = at;
    v.center = at + Vec3::Y * 1.39 - rotation * Vec3::Z * 1.4;
}
fn interact(
    time: Res<Time<Fixed>>,
    mut journey: ResMut<Journey>,
    mut input: ResMut<Controls>,
    mut stations: Query<(
        &Transform,
        &Station,
        &SceneObject,
        Option<&mut ParticleEmitter>,
    )>,
) {
    if let Some((_, ref mut remaining)) = journey.message {
        *remaining -= time.delta_secs();
        if *remaining <= 0. {
            journey.message = None;
        }
    }
    journey.stations = [None; 4];
    let mut nearest = 3.25;
    journey.nearby = None;
    for (t, station, obj, _) in &stations {
        let id = station.id as usize;
        if id >= 4 || !obj.visible {
            continue;
        }
        journey.stations[id] = Some(t.translation.xz());
        let distance = t.translation.distance(journey.position);
        if distance < nearest {
            journey.nearby = Some(id);
            nearest = distance;
        }
    }
    if std::mem::take(&mut input.interact)
        && let Some(id) = journey.nearby
    {
        journey.talk(id);
    }
    for (_, s, _, effect) in &mut stations {
        if let Some(mut fx) = effect
            && let 1..=3 = s.id
        {
            fx.enabled = journey.lit[s.id as usize - 1];
        }
    }
}
fn follow(
    journey: Res<Journey>,
    mut walkers: Query<(&mut Transform, &mut Walker)>,
    mut players: Query<&mut Player>,
    views: Query<&Orbit>,
    nav: Res<Navigation>,
    barriers: Res<Barriers>,
    mut home: Local<Option<Vec3>>,
) {
    for mut player in &mut players {
        player.set_blend(journey.stride);
    }
    let (Ok((mut pose, mut walker)), Ok(camera), Some(mesh)) =
        (walkers.single_mut(), views.single(), nav.0.values().next())
    else {
        return;
    };
    let origin = *home.get_or_insert(pose.translation);
    if journey.reset {
        pose.translation = origin;
        pose.rotation = Quat::IDENTITY;
    }
    let player = journey.position.xz();
    // Reserve the center of the camera for the courier. Keep the wisp on
    // the shoulder with a clear line to the player, even during an orbit.
    let right = Vec2::from_angle(-camera.yaw);
    let goal = [1.83, -1.83]
        .map(|side| player + right * side)
        .into_iter()
        .find(|&p| mesh.clear(player, p, &barriers.0))
        .unwrap_or(player);
    walker.active = pose.translation.xz().distance(goal) > if goal == player { 1.6 } else { 0.35 };
    if Vec2::from(walker.target).distance(goal) > 0.24 {
        walker.target = goal.into();
    }
}
