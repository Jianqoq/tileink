//! Coastal field survey. Mission sites and the player are persistent, while
//! the forest streams independently of interaction and simulation state.
use bevy_app::{App, FixedUpdate, Plugin, PostUpdate, Startup, Update};
use bevy_ecs::prelude::*;
use bevy_input::{ButtonInput, keyboard::KeyCode};
use bevy_reflect::Reflect;
use bevy_time::{Fixed, Time, Virtual};
use bevy_transform::components::{GlobalTransform, Transform};
use glam::{Quat, Vec2, Vec3, Vec3Swizzles};
use tileink_runtime::{
    bevy_tileink::{WindowScene, ui::UiNode},
    camera::Orbit,
    editor::{Components, partition::StreamOrigin},
    project::GameProject,
    quality::{GraphicsMenu, MenuState},
};

#[derive(Default)]
pub struct Game;

mod terminal;
pub use terminal::Pendant;

#[derive(Component, Reflect, Default)]
#[reflect(Component)]
pub struct Ranger;

#[derive(Component, Reflect, Default)]
#[reflect(Component)]
pub struct Stride {
    pub side: f32,
    pub flex: f32,
}

#[derive(Component, Reflect, Default)]
#[reflect(Component)]
pub struct Station {
    pub online: bool,
}

/// Local half widths. Streaming the trunk brings its collision along,
/// without keeping the distant forest in the simulation.
#[derive(Component, Reflect, Default)]
#[reflect(Component)]
pub struct Footprint {
    pub width: f32,
    pub depth: f32,
}

impl GameProject for Game {
    fn register(types: &mut Components) -> anyhow::Result<()> {
        types.register::<Ranger>()?;
        types.register::<Stride>()?;
        types.register::<Footprint>()?;
        types.register::<Pendant>()?;
        types.register::<Station>()
    }
}

#[derive(Resource, Default)]
struct Trek {
    yaw: f32,
    phase: f32,
    storm: f32,
    invert: bool,
    paused: bool,
}

impl Plugin for Game {
    fn build(&self, app: &mut App) {
        app.add_plugins(GraphicsMenu::for_game("Headland"))
            .init_resource::<Trek>()
            .insert_resource(StreamOrigin(Vec3::ZERO))
            .add_systems(Startup, init)
            .add_systems(
                FixedUpdate,
                walk.run_if(|menu: Res<MenuState>| !menu.is_open()),
            )
            .add_systems(Update, (forecast, terminal::swing))
            .add_systems(PostUpdate, signal);
    }
}

pub fn camera(at: Vec3, yaw: f32) -> Orbit {
    Orbit {
        center: at + Vec3::Y * 1.23 + Quat::from_rotation_y(yaw) * Vec3::NEG_Z * 1.5,
        radius: 46.,
        yaw,
        pitch: 0.14,
        distance: 6.6,
    }
}

#[derive(Component)]
struct Status;
fn init(
    mut commands: Commands,
    views: Query<(), With<Orbit>>,
    ranger: Query<&Transform, With<Ranger>>,
    mut origin: ResMut<StreamOrigin>,
    mut trek: ResMut<Trek>,
) {
    let Ok(t) = ranger.single() else { return };
    origin.0 = t.translation;
    let facing = t.rotation * Vec3::Z;
    trek.yaw = facing.x.atan2(facing.z);
    if views.is_empty() {
        commands.spawn(camera(t.translation, trek.yaw));
    }
    commands.spawn((
        Status,
        UiNode {
            anchor: [0., 0.],
            pivot: [0., 0.],
            offset: [24., 24.],
            size: [348., 38.],
            action: String::new(),
            text: String::new(),
            foreground: [255, 234, 189, 255],
            background: [12, 24, 28, 219],
            font_size: 14.,
            radius: 6.,
            order: -1,
            ..Default::default()
        },
    ));
}

// The continuous plateau ends at the high-water mark. Keep the player
// on dry land and slide along the stone foundations of the signal towers.
fn constrain(mut point: Vec2, stations: impl Iterator<Item = Vec2>) -> Vec2 {
    for center in stations {
        let d = point - center;
        if d.length_squared() < 1.9 * 1.9 {
            point = center + d.try_normalize().unwrap_or(Vec2::Y) * 1.9;
        }
    }
    point.clamp(Vec2::new(-1440., -760.), Vec2::new(5.8, 760.))
}

fn slide(point: Vec2, world: &GlobalTransform, bounds: &Footprint) -> Vec2 {
    let (scale, rotation, center) = world.to_scale_rotation_translation();
    let limit = scale.xz().abs() * Vec2::new(bounds.width, bounds.depth).max(Vec2::ZERO)
        + Vec2::splat(0.27);
    let delta = point - center.xz();
    if delta.length_squared() > limit.length_squared() {
        return point;
    }
    let mut local = (rotation.inverse() * Vec3::new(delta.x, 0., delta.y)).xz();
    let penetration = limit - local.abs();
    if penetration.min_element() <= 0. {
        return point;
    }
    if penetration.x < penetration.y {
        local.x = limit.x.copysign(local.x);
    } else {
        local.y = limit.y.copysign(local.y);
    }
    center.xz() + (rotation * Vec3::new(local.x, 0., local.y)).xz()
}

#[test]
fn streamed_collision_respects_rotated_and_scaled_local_boxes() {
    let pose = GlobalTransform::from(
        Transform::from_rotation(Quat::from_rotation_y(std::f32::consts::FRAC_PI_2))
            .with_scale(Vec3::splat(2.)),
    );
    let bounds = Footprint {
        width: 1.,
        depth: 2.,
    };
    assert!((slide(Vec2::new(1., 2.), &pose, &bounds) - Vec2::new(1., 2.27)).length() < 1e-4);
    let outside = Vec2::new(0., 3.);
    assert_eq!(slide(outside, &pose, &bounds), outside);
}

type TowerFilter = (With<Station>, Without<Ranger>, Without<Stride>);

#[derive(bevy_ecs::system::SystemParam)]
struct Coast<'w, 's> {
    obstacles: Query<'w, 's, (&'static GlobalTransform, &'static Footprint)>,
    sites: Query<'w, 's, &'static Transform, TowerFilter>,
    origin: ResMut<'w, StreamOrigin>,
}

fn walk(
    time: Res<Time<Fixed>>,
    keys: Res<ButtonInput<KeyCode>>,
    mut trek: ResMut<Trek>,
    mut coast: Coast,
    mut hero: Query<&mut Transform, With<Ranger>>,
    mut limbs: Query<(&mut Transform, &Stride), Without<Ranger>>,
    mut views: Query<&mut Orbit>,
) {
    let Ok(mut hero) = hero.single_mut() else {
        return;
    };
    let dt = time.delta_secs();
    let axis = |a, b| (keys.pressed(a) as i32 - keys.pressed(b) as i32) as f32;
    trek.yaw += axis(KeyCode::KeyA, KeyCode::KeyD) * dt * 1.72;
    let rot = Quat::from_rotation_y(trek.yaw);
    let speed = if keys.pressed(KeyCode::ShiftLeft) {
        7.
    } else {
        3.
    };
    let travel = axis(KeyCode::KeyW, KeyCode::KeyS) * speed * dt;
    let start = hero.translation.xz();
    let mut next = start + (rot * Vec3::NEG_Z).xz() * travel;
    if travel != 0. {
        for (global, bounds) in &coast.obstacles {
            next = slide(next, global, bounds);
        }
    }
    let point = constrain(next, coast.sites.iter().map(|t| t.translation.xz()));
    let moved = point.distance(start);
    trek.phase = (trek.phase + moved * 3.4 * travel.signum()).rem_euclid(std::f32::consts::TAU);
    let swing = if moved > 1e-5 { trek.phase.sin() } else { 0. };
    hero.translation = Vec3::new(point.x, 3. + swing.abs() * 0.045, point.y);
    hero.rotation = rot;
    coast.origin.0 = hero.translation;
    coast.origin.0.y = 3.;
    for (mut pose, limb) in &mut limbs {
        pose.rotation = Quat::from_rotation_x(limb.rotation(swing));
    }
    for mut view in &mut views {
        *view = camera(coast.origin.0, trek.yaw);
    }
}

impl Stride {
    // The elbow and knee are parented to the swinging limb. Bend only on
    // the recovery half of the gait so the planted boot remains extended.
    fn rotation(&self, swing: f32) -> f32 {
        let phase = swing * self.side;
        if self.flex == 0. {
            phase * 0.58
        } else {
            self.flex * phase.max(0.)
        }
    }
}

#[test]
fn recovery_bends_only_one_knee_and_rest_releases_it() {
    let knee = Stride {
        side: 1.,
        flex: -0.55,
    };
    let other = Stride { side: -1., ..knee };
    assert!(knee.rotation(0.8) < 0.);
    assert_eq!(other.rotation(0.8), 0.);
    assert_eq!(knee.rotation(0.), 0.);
    assert_eq!(knee.rotation(0.8), other.rotation(-0.8));
}

fn forecast(
    keys: Res<ButtonInput<KeyCode>>,
    menu: Res<MenuState>,
    mut trek: ResMut<Trek>,
    mut window: ResMut<WindowScene>,
    mut clock: ResMut<Time<Virtual>>,
) {
    if menu.is_open() {
        if !clock.is_paused() {
            clock.pause();
            trek.paused = true;
        }
        return;
    }
    if trek.paused {
        clock.unpause();
        trek.paused = false;
    }
    let sky = &mut window.settings.weather;
    if keys.just_pressed(KeyCode::KeyT) {
        sky.hour = (sky.hour + 12.) % 24.;
    }
    if keys.just_pressed(KeyCode::KeyB) {
        trek.invert = !trek.invert;
    }
    let storm = (clock.elapsed_secs() % 110. > 65.) ^ trek.invert;
    let rate = clock.delta_secs() / 7.;
    trek.storm += (f32::from(u8::from(storm)) - trek.storm).clamp(-rate, rate);
    sky.coverage = 0.32 + 0.61 * trek.storm;
    sky.fog = 0.006 + 0.021 * trek.storm;
}

fn signal(
    keys: Res<ButtonInput<KeyCode>>,
    menu: Res<MenuState>,
    origin: Res<StreamOrigin>,
    trek: Res<Trek>,
    mut sites: Query<(&Transform, &mut Station)>,
    mut labels: Query<&mut UiNode, With<Status>>,
) {
    let Ok(mut label) = labels.single_mut() else {
        return;
    };
    label.visible = !menu.is_open();
    if !label.visible {
        return;
    }
    let total = sites.iter().len();
    let mut count = 0;
    let mut closest = None;
    for (pose, mut station) in &mut sites {
        let delta = pose.translation - origin.0;
        let d = delta.xz().length();
        if keys.just_pressed(KeyCode::KeyR) {
            station.online = false;
        } else if keys.just_pressed(KeyCode::KeyE) && d <= 4.5 {
            station.online = true;
        }
        if station.online {
            count += 1;
        } else if closest.is_none_or(|(r, _)| d < r) {
            closest = Some((d, delta));
        }
    }
    let task = match closest {
        None => "Network restored    R   Restart".to_string(),
        Some((d, _)) if d <= 4.5 => "E    Activate beacon".to_string(),
        Some((d, delta)) => {
            let local = Quat::from_rotation_y(-trek.yaw) * delta;
            let direction = if local.x.abs() < -0.15 * local.z {
                "Ahead"
            } else if local.x < 0. {
                "Left"
            } else {
                "Right"
            };
            format!("Beacon   {d:.0} m    {direction}")
        }
    };
    label.text = format!("HEADLAND     {count}/{total}      {task}");
}

#[test]
fn coast_clamps_and_tower_preserves_tangent() {
    let tower = Vec2::new(3., -32.);
    assert_eq!(
        constrain(tower, std::iter::once(tower)),
        tower + Vec2::Y * 1.9
    );
    assert_eq!(
        constrain(Vec2::new(20., 0.), std::iter::empty()),
        Vec2::new(5.8, 0.)
    );
    assert_eq!(constrain(Vec2::ZERO, std::iter::once(tower)), Vec2::ZERO);
}

#[test]
fn signal_requires_proximity_and_survives_moving_to_another_cell() {
    use bevy_ecs::system::RunSystemOnce;
    let mut app = App::new();
    app.add_plugins(GraphicsMenu::for_game("Headland"));
    app.init_resource::<ButtonInput<KeyCode>>()
        .init_resource::<Trek>()
        .insert_resource(StreamOrigin(Vec3::ZERO));
    let w = app.world_mut();
    let id = w
        .spawn((Station::default(), Transform::from_xyz(0., 0., -32.)))
        .id();
    w.spawn((Status, UiNode::default()));
    w.resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::KeyE);
    app.world_mut().run_system_once(signal).unwrap();
    assert!(!app.world().get::<Station>(id).unwrap().online);
    app.world_mut().resource_mut::<StreamOrigin>().0.z = -29.;
    app.world_mut().run_system_once(signal).unwrap();
    app.world_mut().resource_mut::<StreamOrigin>().0.z = -148.;
    app.world_mut().run_system_once(signal).unwrap();
    assert!(app.world().get::<Station>(id).unwrap().online);
    app.world_mut()
        .resource_mut::<ButtonInput<KeyCode>>()
        .press(KeyCode::KeyR);
    app.world_mut().run_system_once(signal).unwrap();
    assert!(!app.world().get::<Station>(id).unwrap().online);
}
