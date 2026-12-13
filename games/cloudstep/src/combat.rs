//! Guard collision uses the physics world's broad and narrow phase. Query
//! before steering so the attack sees the poses displayed on the previous tick.
use super::*;
use avian3d::prelude::{Collider, SpatialQuery, SpatialQueryFilter};

pub const HEALTH: u8 = 3;
const COOLDOWN: f32 = 0.65;
const ACTIVE: f32 = 0.3;
const REACH: f32 = 2.55;

#[derive(Component, Reflect, Default)]
#[reflect(Component)]
#[require(Flight)]
pub struct Guard {}
#[derive(Component, Default)]
pub(super) struct Flight {
    home: Option<Vec3>,
    state: Brain,
}
#[derive(Component, Reflect, Default)]
#[reflect(Component)]
pub struct Pulse {}

type Patrol<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut SceneObject,
        &'static mut Transform,
        &'static mut Flight,
    ),
    (With<Guard>, Without<Pilot>, Without<Pulse>),
>;
type Effect<'w, 's> = Query<
    'w,
    's,
    (&'static mut Transform, &'static mut SceneObject),
    (With<Pulse>, Without<Pilot>),
>;
pub(super) fn fight(
    time: Res<Time<Fixed>>,
    mut run: ResMut<Run>,
    mut input: ResMut<Controls>,
    hero: Query<&Transform, With<Pilot>>,
    mut guards: Patrol,
    space: SpatialQuery,
    mut cues: MessageWriter<Cue>,
) {
    let Ok(hero) = hero.single() else { return };
    let dt = time.delta_secs();
    run.immunity = (run.immunity - dt).max(0.);
    run.pulse = (run.pulse - dt).max(0.);
    if std::mem::take(&mut input.attack) && run.pulse == 0. {
        run.pulse = COOLDOWN;
        cues.write(Cue::Pulse);
    }
    let center = hero.translation + Vec3::Y * 0.83;
    let (age, radius) = wave_size(&run);
    if (age < 1. || run.immunity == 0.) && run.cleared < run.guards {
        let shape = Collider::sphere(if age < 1. { radius } else { 0.44 });
        for id in space.shape_intersections(
            &shape,
            center,
            Quat::IDENTITY,
            &SpatialQueryFilter::default(),
        ) {
            let Ok((mut node, _, _)) = guards.get_mut(id) else {
                continue;
            };
            if !node.visible {
                continue;
            }
            if age < 1. {
                node.visible = false;
                run.cleared += 1;
                cues.write(Cue::Clear);
            } else {
                run.health = run.health.saturating_sub(1);
                run.immunity = 1.2;
                cues.write(Cue::Hurt);
                if run.health == 0 {
                    run.screen = Screen::Down;
                }
                break;
            }
        }
    }
    for (node, mut pose, mut flight) in &mut guards {
        if !node.visible {
            continue;
        }
        let home = *flight.home.get_or_insert(pose.translation);
        if run.night {
            let (next, warning) =
                flight
                    .state
                    .steer(home, pose.translation, center, dt, run.elapsed);
            if warning {
                cues.write(Cue::Warn);
            }
            pose.translation = next;
            continue;
        }
        let phase = run.elapsed * 2.7 + home.z;
        let goal = if home.distance(center) < 3.2 {
            center
        } else {
            home + Vec3::new(phase.cos() * 0.45, phase.sin() * 0.2, 0.)
        };
        let offset = goal - pose.translation;
        pose.translation += offset.clamp_length_max(2.65 * dt);
    }
}
fn wave_size(run: &Run) -> (f32, f32) {
    let age = (COOLDOWN - run.pulse) / ACTIVE;
    (age, 0.4 + (REACH - 0.4) * age.min(1.))
}

pub(super) fn wave(run: Res<Run>, hero: Query<&Transform, With<Pilot>>, mut waves: Effect) {
    let Ok(hero) = hero.single() else { return };
    let (age, radius) = wave_size(&run);
    for (mut pose, mut node) in &mut waves {
        node.visible = age < 1.;
        if node.visible {
            pose.translation = hero.translation + Vec3::Y * 0.83;
            pose.scale = Vec3::new(radius, 1. - age * 0.94, radius);
            pose.rotation = Quat::from_rotation_y(age * 1.3);
        }
    }
}

// Moonrise sentries announce a dive, then commit to a fixed destination.
// Sidestepping after the warning lets the pilot dodge and counterattack.
#[derive(Default)]
enum Brain {
    #[default]
    Patrol,
    Windup(f32),
    Dive(Vec3),
    Recover(f32),
    Return,
}
impl Brain {
    fn steer(&mut self, home: Vec3, at: Vec3, target: Vec3, dt: f32, elapsed: f32) -> (Vec3, bool) {
        let mut warn = false;
        let (goal, speed) = match *self {
            Self::Patrol => {
                if home.distance(target) < 4.4 {
                    *self = Self::Windup(0.38);
                    warn = true;
                }
                let phase = elapsed * 2.5 + home.z;
                (
                    home + Vec3::new(phase.cos() * 1.1, 0.24 * phase.sin(), phase.sin() * 0.42),
                    3.,
                )
            }
            Self::Windup(left) => {
                *self = if left > dt {
                    Self::Windup(left - dt)
                } else if home.distance(target) < 5.6 {
                    Self::Dive(target)
                } else {
                    Self::Return
                };
                (home + Vec3::Y * 0.65, 4.)
            }
            Self::Dive(point) => {
                if at.distance(point) <= dt * 9. {
                    *self = Self::Recover(0.46);
                }
                (point, 9.)
            }
            Self::Recover(left) => {
                *self = if left > dt {
                    Self::Recover(left - dt)
                } else {
                    Self::Return
                };
                (at, 0.)
            }
            Self::Return => {
                if home.distance(at) < 0.1 {
                    *self = Self::Patrol;
                }
                (home, 3.8)
            }
        };
        (at + (goal - at).clamp_length_max(speed * dt), warn)
    }
}
#[test]
fn a_dive_is_telegraphed_committed_then_recoverable() {
    let mut ai = Brain::default();
    let mut pos = Vec3::ZERO;
    let mut warnings = 0;
    let mut reached = false;
    for i in 0..150 {
        let target = if i < 26 {
            Vec3::X * 2.
        } else {
            Vec3::NEG_X * 10.
        };
        let (next, warning) = ai.steer(Vec3::ZERO, pos, target, 1. / 60., i as f32 / 60.);
        pos = next;
        warnings += usize::from(warning);
        reached |= pos.distance(Vec3::X * 2.) < 0.01;
    }
    assert_eq!(warnings, 1);
    assert!(reached && matches!(ai, Brain::Patrol));
}
