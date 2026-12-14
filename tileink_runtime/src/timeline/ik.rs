//! Analytic two-bone IK in the root's parent space. Explicit child ordinals
//! keep the chain portable when a placement is duplicated or streamed.
use super::*;
use bevy_app::{AnimationSystems, PostUpdate, PreUpdate};
use bevy_transform::TransformSystems;
use glam::Vec3;
#[derive(Component, Reflect, Clone, Copy, Debug, Serialize, Deserialize)]
#[reflect(Component)]
pub struct TwoBoneIk {
    pub middle: usize,
    pub tip: usize,
    pub target: [f32; 3],
    pub pole: [f32; 3],
    pub weight: f32,
}
impl Default for TwoBoneIk {
    fn default() -> Self {
        Self {
            middle: 0,
            tip: 0,
            target: [1., 1., 0.],
            pole: [0., 0., 1.],
            weight: 1.,
        }
    }
}
impl TwoBoneIk {
    pub fn valid(&self) -> bool {
        (0. ..=1.).contains(&self.weight)
            && self
                .target
                .iter()
                .chain(&self.pole)
                .all(|v| v.is_finite() && v.abs() < 1e8)
    }
    pub fn solve(&self, root: Transform, mid: Transform, tip: Transform) -> Option<[Quat; 2]> {
        let uniform = |s: Vec3| s.min_element() > 0. && s.max_element() - s.min_element() < 1e-5;
        if !self.valid() || !uniform(root.scale) || !uniform(mid.scale) {
            return None;
        }
        let a = mid.translation * root.scale;
        let b = tip.translation * root.scale * mid.scale;
        let (la, lb) = (a.length(), b.length());
        if la.min(lb) < 1e-5 || !(la + lb).is_finite() {
            return None;
        }
        let v = Vec3::from(self.target) - root.translation;
        let dir = v
            .try_normalize()
            .unwrap_or_else(|| (root.rotation * a).normalize());
        let d = v.length().clamp((la - lb).abs().max(1e-6), la + lb);
        let pole = Vec3::from(self.pole) - root.translation;
        let bend = (pole - dir * pole.dot(dir))
            .try_normalize()
            .unwrap_or_else(|| dir.any_orthonormal_vector());
        let x = ((la - lb) * (la + lb) + d * d) / (2. * d);
        let elbow = dir * x + bend * (la * la - x * x).max(0.).sqrt();
        let r = (Quat::from_rotation_arc((root.rotation * a).normalize(), elbow.try_normalize()?)
            * root.rotation)
            .normalize();
        let m = (Quat::from_rotation_arc(
            (mid.rotation * b).normalize(),
            r.inverse() * (dir * d - elbow).try_normalize()?,
        ) * mid.rotation)
            .normalize();
        Some([
            root.rotation.slerp(r, self.weight).normalize(),
            mid.rotation.slerp(m, self.weight).normalize(),
        ])
    }
    pub fn chain(&self, w: &World, root: Entity) -> Option<[Entity; 3]> {
        let mid = *w.get::<Children>(root)?.get(self.middle)?;
        Some([root, mid, *w.get::<Children>(mid)?.get(self.tip)?])
    }
}
// Undo only our own last write before the next animation sample. Without
// this step fractional weights converge to 1 even on a static skeleton.
#[derive(Resource, Default)]
struct Applied(Vec<(Entity, Quat, Quat)>);
fn restore(mut saved: ResMut<Applied>, mut poses: Query<&mut Transform>) {
    for (entity, original, solved) in saved.0.drain(..).rev() {
        if let Ok(mut p) = poses.get_mut(entity)
            && p.rotation == solved
        {
            p.rotation = original;
        }
    }
}
fn solve(
    mut saved: ResMut<Applied>,
    chains: Query<(Entity, &TwoBoneIk)>,
    children: Query<&Children>,
    mut poses: Query<&mut Transform>,
) {
    for (root, ik) in &chains {
        if ik.weight == 0. {
            continue;
        }
        let get = |e, index: usize| children.get(e).ok()?.get(index).copied();
        let Some(mid) = get(root, ik.middle) else {
            continue;
        };
        let Some(tip) = get(mid, ik.tip) else {
            continue;
        };
        let Ok([a, b, c]) = poses.get_many_mut([root, mid, tip]) else {
            continue;
        };
        if let Some([r, m]) = ik.solve(*a, *b, *c) {
            for (id, mut p, result) in [(root, a, r), (mid, b, m)] {
                saved.0.push((id, p.rotation, result));
                p.rotation = result;
            }
        }
    }
}
pub(super) fn install(app: &mut App) {
    app.init_resource::<Applied>()
        .add_systems(PreUpdate, restore)
        .add_systems(
            PostUpdate,
            solve
                .after(AnimationSystems)
                .before(TransformSystems::Propagate),
        );
}
#[test]
fn law_of_cosines_handles_reachable_unreachable_and_collinear_targets() {
    let a = Transform::IDENTITY;
    let b = Transform::from_xyz(1., 0., 0.);
    for goal in [Vec3::new(0., 1., 0.), Vec3::new(2., 2., 1.), Vec3::ZERO] {
        let ik = TwoBoneIk {
            target: goal.into(),
            pole: [0., 1., 0.],
            ..Default::default()
        };
        let [r, m] = ik.solve(a, b, b).unwrap();
        let tip = r * (Vec3::X + m * Vec3::X);
        assert!(
            tip.abs_diff_eq(goal.clamp_length_max(2.), 0.001),
            "{goal} -> {tip}"
        );
    }
    assert!(TwoBoneIk::default().solve(a, a, b).is_none());
}
#[test]
fn fractional_weight_does_not_accumulate() {
    let mut app = App::new();
    install(&mut app);
    let a = app
        .world_mut()
        .spawn((
            Transform::IDENTITY,
            TwoBoneIk {
                weight: 0.4,
                ..Default::default()
            },
        ))
        .id();
    let b = app
        .world_mut()
        .spawn((Transform::from_xyz(1., 0., 0.), ChildOf(a)))
        .id();
    app.world_mut()
        .spawn((Transform::from_xyz(1., 0., 0.), ChildOf(b)));
    app.update();
    let r = app.world().get::<Transform>(a).unwrap().rotation;
    assert_ne!(r, Quat::IDENTITY);
    for _ in 0..8 {
        app.update();
    }
    assert_eq!(r, app.world().get::<Transform>(a).unwrap().rotation);
}
