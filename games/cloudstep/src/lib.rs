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
mod course;
mod particles;
mod save;
pub use course::NightShift;
pub use save::SaveSlot;
mod combat;
mod hud;
mod menu;
mod quality;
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
        t.register::<NightShift>()?;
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
    checkpoint_id: u32,
    pub night: bool,
    pub has_night: bool,
    pub dash: f32,
    pub dash_spent: bool,
    dash_direction: Vec3,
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
    transition: Option<course::Intent>,
    dash: bool,
    attack: bool,
}
impl Plugin for Game {
    fn build(&self, app: &mut App) {
        sound::install(app);
        app.init_resource::<Run>()
            .init_resource::<Controls>()
            .add_systems(
                Startup,
                (
                    start,
                    course::remember,
                    save::load,
                    particles::pool,
                    menu::spawn,
                    quality::spawn,
                )
                    .chain(),
            )
            .add_systems(
                PreUpdate,
                (menu::keys, course::transition, controls)
                    .chain()
                    .after(InputSystems),
            )
            .add_systems(
                FixedUpdate,
                (
                    simulate,
                    combat::fight,
                    combat::wave,
                    collect,
                    particles::simulate,
                    animate,
                    follow,
                )
                    .chain()
                    .run_if(|r: Res<Run>| r.screen == Screen::Playing),
            )
            .add_systems(
                Update,
                (
                    menu::click,
                    menu::show,
                    quality::update,
                    save::capture,
                    hud::update,
                )
                    .chain(),
            );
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
    prisms: Query<(Entity, &SceneObject), With<Prism>>,
    guards: Query<(Entity, &SceneObject), With<Guard>>,
    views: Query<(), With<Orbit>>,
) {
    let Ok(p) = player.single() else { return };
    run.start = p.translation;
    run.checkpoint = run.start;
    // Hidden objectives are disabled level variants. Keep them out of the
    // active queries even on restart without modifying the editor's world.
    for (id, obj) in &prisms {
        if obj.visible {
            run.total += 1;
        } else {
            commands.entity(id).remove::<Prism>();
        }
    }
    for (id, obj) in &guards {
        if obj.visible {
            run.guards += 1;
        } else {
            commands.entity(id).remove::<Guard>();
        }
    }
    run.health = combat::HEALTH;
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
    input.dash |= keys.just_pressed(Key::ShiftLeft) || keys.just_pressed(Key::ShiftRight);
    input.attack |= keys.just_pressed(Key::KeyE);
}
type Platforms<'w, 's> =
    Query<'w, 's, (&'static Transform, &'static SceneObject), (With<Island>, Without<Pilot>)>;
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
    // One impulse per landing. Keep the heading locked across camera turns.
    if std::mem::take(&mut input.dash) && !run.dash_spent {
        run.dash = 0.18;
        run.dash_spent = true;
        run.dash_direction = dir.try_normalize().unwrap_or(t.rotation * Vec3::NEG_Z);
        run.immunity = run.immunity.max(run.dash);
        cues.write(Cue::Dash);
    }
    let last = t.translation;
    if run.dash > 0. {
        run.dash = (run.dash - dt).max(0.);
        // Return steering authority at the end of the impulse. Feeding
        // dash momentum into normal air control slides past narrow ledges.
        let speed = if run.dash == 0. {
            cfg.speed.clamp(1., 18.)
        } else {
            15.
        };
        run.speed = run.dash_direction * speed;
    } else {
        run.speed.y -= 20. * dt;
    }
    t.translation += run.speed * dt;
    run.grounded = false;
    // Swept downward crossing catches fast landings. Platforms are one-way.
    if run.speed.y <= 0. {
        for (island, obj) in &islands {
            if !obj.visible {
                continue;
            }
            let top = island.translation;
            let d = t.translation - top;
            let r = island.scale.x.abs().min(island.scale.z.abs());
            if last.y >= top.y && d.y <= 0. && d.x * d.x + d.z * d.z <= (r * 0.98).powi(2) {
                run.grounded = true;
                t.translation.y = top.y;
                run.speed.y = 0.;
                run.checkpoint = top;
                run.checkpoint_id = obj.id;
                if run.dash == 0. {
                    run.dash_spent = false;
                }
            }
        }
    }
    if t.translation.y < run.checkpoint.y - 6. {
        t.translation = run.checkpoint;
        run.speed = Vec3::ZERO;
        run.dash_spent = false;
        run.falls = run.falls.saturating_add(1);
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
    } else if run.dash > 0. {
        1.28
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
