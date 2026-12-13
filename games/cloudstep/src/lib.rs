//! Cloudstep. The same Bevy plugin runs inside Studio and the exported game.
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
use glam::{Quat, Vec2, Vec3};
use tileink_runtime::{
    bevy_tileink::SceneObject, camera::Orbit, editor::Components, project::GameProject,
};
mod combat;
mod hud;
mod menu;
mod sound;
pub use combat::{Guard, Pulse};
pub use menu::Screen;
use sound::Cue;
pub use sound::Silent;

#[derive(Default)]
pub struct Game;
#[derive(Component, Reflect)]
#[reflect(Component)]
pub struct Pilot {
    pub speed: f32,
    pub jump: f32,
}
impl Default for Pilot {
    fn default() -> Self {
        Self {
            speed: 6.8,
            jump: 8.5,
        }
    }
}
#[derive(Component, Reflect, Default)]
#[reflect(Component)]
pub struct Island {}
#[derive(Component, Reflect, Default)]
#[reflect(Component)]
pub struct Prism {}
#[derive(Component, Reflect, Default)]
#[reflect(Component)]
pub struct Summit {}
#[derive(Component, Reflect, Default)]
#[reflect(Component)]
pub struct Limb {
    pub reverse: bool,
}

impl GameProject for Game {
    fn register(t: &mut Components) -> anyhow::Result<()> {
        t.register::<Pilot>()?;
        t.register::<Island>()?;
        t.register::<Prism>()?;
        t.register::<Summit>()?;
        t.register::<Limb>()?;
        t.register::<Guard>()?;
        t.register::<Pulse>()?;
        t.register_ui_action("cloudstep.continue", "Start / resume / retry")
    }
}
#[derive(Resource, Default)]
pub struct Run {
    start: Vec3,
    checkpoint: Vec3,
    speed: Vec3,
    phase: f32,
    grounded: bool,
    grace: f32,
    pub count: usize,
    pub total: usize,
    pub screen: Screen,
    pub health: u8,
    pub cleared: usize,
    pub guards: usize,
    pub pulse: f32,
    immunity: f32,
    pub falls: u32,
    pub elapsed: f32,
}
#[derive(Resource, Default)]
struct Controls {
    axis: Vec2,
    jump: f32,
    restart: bool,
    attack: bool,
}
impl Plugin for Game {
    fn build(&self, app: &mut App) {
        sound::install(app);
        app.init_resource::<Run>()
            .init_resource::<Controls>()
            .add_systems(Startup, (start, menu::spawn))
            .add_systems(
                PreUpdate,
                (menu::keys, controls).chain().after(InputSystems),
            )
            .add_systems(
                FixedUpdate,
                (
                    combat::reset,
                    simulate,
                    combat::fight,
                    combat::wave,
                    collect,
                    animate,
                    follow,
                )
                    .chain()
                    .run_if(|r: Res<Run>| r.screen == Screen::Playing),
            )
            .add_systems(Update, (menu::show, hud::update).chain());
    }
}
pub fn camera(position: Vec3) -> Orbit {
    Orbit {
        center: position + Vec3::Y * 0.98 - Vec3::Z * 1.25,
        radius: 3.,
        yaw: 0.,
        pitch: 0.32,
        distance: 6.1,
    }
}
fn start(
    mut commands: Commands,
    mut run: ResMut<Run>,
    player: Query<&Transform, With<Pilot>>,
    prisms: Query<(), With<Prism>>,
    guards: Query<(), With<Guard>>,
    views: Query<(), With<Orbit>>,
) {
    let Ok(p) = player.single() else { return };
    run.start = p.translation;
    run.checkpoint = run.start;
    run.total = prisms.iter().count();
    run.health = combat::HEALTH;
    run.guards = guards.iter().count();
    run.grounded = true;
    if views.is_empty() {
        commands.spawn(camera(run.start));
    }
}
fn controls(
    keys: Res<ButtonInput<Key>>,
    buttons: Res<ButtonInput<MouseButton>>,
    mouse: Res<AccumulatedMouseMotion>,
    wheel: Res<AccumulatedMouseScroll>,
    run: Res<Run>,
    mut input: ResMut<Controls>,
    mut views: Query<&mut Orbit>,
) {
    if run.screen != Screen::Playing {
        return;
    }
    let axis = |a, b| (keys.pressed(a) as i8 - keys.pressed(b) as i8) as f32;
    let Ok(mut view) = views.single_mut() else {
        return;
    };
    if buttons.pressed(MouseButton::Right) {
        view.rotate(mouse.delta * 0.58);
        view.pitch = view.pitch.clamp(0.05, 1.1);
    }
    view.zoom(wheel.delta.y);
    view.distance = view.distance.clamp(3.6, 10.);
    if keys.just_pressed(Key::KeyC) {
        *view = camera(view.center - Vec3::Y * 0.98 + Vec3::Z * 1.25)
    }
    input.axis =
        Vec2::new(axis(Key::KeyD, Key::KeyA), axis(Key::KeyS, Key::KeyW)).clamp_length_max(1.);
    if keys.just_pressed(Key::Space) {
        input.jump = 0.14;
    }
    input.attack |= keys.just_pressed(Key::KeyE);
}
type Platforms<'w, 's> = Query<'w, 's, &'static Transform, (With<Island>, Without<Pilot>)>;
fn simulate(
    time: Res<Time<Fixed>>,
    mut run: ResMut<Run>,
    mut input: ResMut<Controls>,
    mut view: Query<&mut Orbit>,
    mut player: Query<(&mut Transform, &Pilot)>,
    islands: Platforms,
    mut cues: MessageWriter<Cue>,
) {
    let (Ok((mut t, cfg)), Ok(mut cam)) = (player.single_mut(), view.single_mut()) else {
        return;
    };
    if std::mem::take(&mut input.restart) {
        *run = Run {
            start: run.start,
            checkpoint: run.start,
            grounded: true,
            total: run.total,
            guards: run.guards,
            screen: Screen::Playing,
            health: combat::HEALTH,
            ..Default::default()
        };
        t.translation = run.start;
        t.rotation = Quat::IDENTITY;
        *cam = camera(run.start);
        *input = Controls::default();
        return;
    }
    let dt = time.delta_secs();
    run.elapsed += dt;
    let dir = Quat::from_rotation_y(cam.yaw) * Vec3::new(input.axis.x, 0., input.axis.y);
    let target = dir * cfg.speed.clamp(1., 18.);
    let delta = target - Vec3::new(run.speed.x, 0., run.speed.z);
    let accel = if run.grounded { 54. } else { 28. };
    run.speed += delta.clamp_length_max(accel * dt);
    if dir.length_squared() > 0.01 {
        t.rotation = t.rotation.slerp(
            Quat::from_rotation_y((-dir.x).atan2(-dir.z)),
            1. - (-18. * dt).exp(),
        );
    }
    run.grace = if run.grounded {
        0.1
    } else {
        (run.grace - dt).max(0.)
    };
    if input.jump > 0. && run.grace > 0. {
        cues.write(Cue::Jump);
        run.speed.y = cfg.jump.clamp(1., 20.);
        input.jump = 0.;
        run.grace = 0.;
    }
    input.jump = (input.jump - dt).max(0.);
    let last = t.translation;
    run.speed.y -= 20. * dt;
    t.translation += run.speed * dt;
    run.grounded = false;
    // Swept downward crossing catches fast landings. Platforms are one-way.
    if run.speed.y <= 0. {
        for island in &islands {
            let top = island.translation;
            let d = t.translation - top;
            let r = island.scale.x.abs().min(island.scale.z.abs());
            if last.y >= top.y && d.y <= 0. && d.x * d.x + d.z * d.z <= (r * 0.98).powi(2) {
                run.grounded = true;
                t.translation.y = top.y;
                run.speed.y = 0.;
                run.checkpoint = top;
            }
        }
    }
    if t.translation.y < run.checkpoint.y - 6. {
        t.translation = run.checkpoint;
        run.speed = Vec3::ZERO;
        run.falls += 1;
        run.immunity = 1.;
        cues.write(Cue::Hurt);
        cam.center = camera(t.translation).center;
    }
}
fn collect(
    mut run: ResMut<Run>,
    player: Query<&Transform, With<Pilot>>,
    mut gems: Query<(&Transform, &mut SceneObject), With<Prism>>,
    goal: Query<&Transform, With<Summit>>,
    mut cues: MessageWriter<Cue>,
) {
    let Ok(p) = player.single() else { return };
    if run.health == 0 {
        return;
    }
    for (t, mut g) in &mut gems {
        if g.visible && (p.translation + Vec3::Y * 0.92).distance(t.translation) < 1.18 {
            g.visible = false;
            run.count += 1;
            cues.write(Cue::Prism);
        }
    }
    if run.cleared == run.guards
        && run.count == run.total
        && goal
            .iter()
            .any(|t| t.translation.distance(p.translation) < 1.38)
    {
        run.screen = Screen::Summit;
        cues.write(Cue::Victory);
    }
}
fn animate(
    time: Res<Time<Fixed>>,
    mut run: ResMut<Run>,
    mut limbs: Query<(&Limb, &mut Transform)>,
    mut gems: Query<&mut Transform, (With<Prism>, Without<Limb>)>,
) {
    let speed = Vec2::new(run.speed.x, run.speed.z).length();
    run.phase += speed * time.delta_secs() * 2.35;
    let swing = if run.screen != Screen::Playing {
        0.
    } else if run.grounded {
        run.phase.sin() * (speed * 0.115).min(0.82)
    } else {
        0.76
    };
    for (limb, mut t) in &mut limbs {
        t.rotation = Quat::from_rotation_x(if limb.reverse { -swing } else { swing });
    }
    for mut t in &mut gems {
        t.rotate_y(1.8 * time.delta_secs());
    }
}
fn follow(
    time: Res<Time<Fixed>>,
    mut views: Query<&mut Orbit>,
    player: Query<&Transform, With<Pilot>>,
) {
    if let (Ok(mut v), Ok(p)) = (views.single_mut(), player.single()) {
        let target = p.translation + Vec3::Y * 0.98 - Quat::from_rotation_y(v.yaw) * Vec3::Z * 1.25;
        let k = 1. - (-time.delta_secs() * 12.).exp();
        v.center = v.center.lerp(target, k);
    }
}
