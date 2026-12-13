//! Small reusable world-space fragments share the prism mesh. The pool has
//! stable motion IDs and no entity creation or deletion during a run.
use super::*;
const CAPACITY: u32 = 64;
#[derive(Component, Default)]
pub(super) struct Spark {
    velocity: Vec3,
    remaining: f32,
    life: f32,
}
pub(super) fn pool(
    mut commands: Commands,
    objects: Query<&SceneObject>,
    prisms: Query<&SceneObject, With<Prism>>,
) {
    let Some(gem) = prisms.iter().next() else {
        return;
    };
    let base = objects.iter().map(|o| o.id).max().unwrap_or_default();
    let Some(end) = base.checked_add(CAPACITY) else {
        return;
    };
    for id in base + 1..=end {
        commands.spawn((
            Spark::default(),
            SceneObject {
                id,
                source: gem.source,
                visible: false,
            },
        ));
    }
}
pub(super) fn reset(w: &mut World) {
    for (mut spark, mut node) in w.query::<(&mut Spark, &mut SceneObject)>().iter_mut(w) {
        spark.remaining = 0.;
        node.visible = false;
    }
}
type Sparks<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut Spark,
        &'static mut Transform,
        &'static mut SceneObject,
    ),
    Without<Pilot>,
>;
pub(super) fn simulate(
    time: Res<Time<Fixed>>,
    run: Res<Run>,
    hero: Query<&Transform, With<Pilot>>,
    mut cues: MessageReader<Cue>,
    mut sparks: Sparks,
) {
    let Ok(t) = hero.single() else { return };
    let dt = time.delta_secs();
    let mut burst = if run.dash > 0. { 2 } else { 0 };
    for cue in cues.read() {
        burst += match cue {
            Cue::Prism | Cue::Clear => 18,
            Cue::Victory => 40,
            Cue::Pulse | Cue::Dash => 12,
            Cue::Hurt | Cue::Jump => 8,
            _ => 0,
        };
    }
    let total = burst.max(1) as f32;
    for (mut spark, mut pose, mut obj) in &mut sparks {
        spark.remaining = (spark.remaining - dt).max(0.);
        if spark.remaining == 0. && burst > 0 {
            burst -= 1;
            let phase = burst as f32 / total * std::f32::consts::TAU + run.elapsed * 5.;
            let seed = (obj.id % 17) as f32 / 17.;
            let radial = Vec3::new(phase.cos(), 0., phase.sin());
            let trail = run.dash > 0.;
            pose.translation = t.translation + Vec3::Y * 0.75 + radial * 0.28;
            spark.velocity = if trail {
                -run.speed * 0.25 + radial * 1.65
            } else {
                radial * (2.4 + seed * 1.2) + Vec3::Y * (seed * 4.)
            };
            spark.life = if trail { 0.27 } else { 0.36 + seed * 0.24 };
            spark.remaining = spark.life;
        }
        obj.visible = spark.remaining > 0.;
        if obj.visible {
            spark.velocity.y -= 7. * dt;
            pose.translation += spark.velocity * dt;
            pose.rotation = Quat::from_rotation_z(spark.remaining * 9.)
                * Quat::from_rotation_x(spark.life * 6.);
            pose.scale = Vec3::splat(0.19 * spark.remaining / spark.life);
        }
    }
}
