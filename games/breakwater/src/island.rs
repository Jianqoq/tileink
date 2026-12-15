//! Persistent shore anchors own gameplay. Streaming a proxy or evicting
//! the detailed village cannot despawn the pilot or reset a lit beacon.
use super::*;
use tileink_runtime::bevy_tileink::PointEmitter;
use tileink_runtime::editor::partition::{CellState, WorldCell};

#[derive(Component)]
pub(super) struct Beacon;

// Keep the quest state across the whole archipelago but only submit local
// lights near the pilot. The renderer has a finite punctual light table.
pub(super) fn visibility(
    helm: Res<Helm>,
    shores: Query<&Transform, With<Shore>>,
    mut lamps: Query<(&ChildOf, &mut PointEmitter), With<Beacon>>,
) {
    for (parent, mut light) in &mut lamps {
        light.enabled = shores
            .get(parent.parent())
            .is_ok_and(|t| t.translation.xz().distance_squared(helm.position) < 160. * 160.);
    }
}

#[derive(Clone, Copy)]
struct Landing {
    id: Entity,
    center: Vec3,
    rotation: Quat,
}
impl Landing {
    fn at(self, p: Vec2) -> Vec3 {
        self.center + self.rotation * Vec3::new(p.x, if p.y > 29. { 2.115 } else { 2.25 }, p.y)
    }
    fn yaw(self) -> f32 {
        let axis = self.rotation * Vec3::Z;
        axis.x.atan2(axis.z)
    }
}
const PIER: Vec2 = Vec2::new(0., 35.5);
const TOWER: Vec2 = Vec2::new(0., -21.);
#[derive(Resource, Default)]
pub struct Expedition {
    keeper: Option<Entity>,
    dock: Option<Landing>,
    island: Option<Landing>,
    local: Vec2,
    yaw: f32,
    lit: std::collections::HashSet<Entity>,
    total: usize,
}
impl Expedition {
    pub fn ashore(&self) -> bool {
        self.island.is_some()
    }
    pub fn lights(&self) -> usize {
        self.lit.len()
    }
    pub(super) fn message(&self) -> String {
        match self.island {
            Some(_) if self.local.distance(PIER) < 3. => {
                "E   Board launch      /      W   Walk inland".into()
            }
            Some(i) if self.lit.contains(&i.id) => format!(
                "Beacon lit     /     Return to pier   {:.0} m",
                self.local.distance(PIER)
            ),
            Some(_) if self.local.distance(TOWER) < 8. => "E   Light the beacon".into(),
            Some(_) => format!(
                "On foot     /     Lighthouse   {:.0} m",
                self.local.distance(TOWER)
            ),
            None if self.dock.is_some() => "E   Moor and go ashore".into(),
            None => "W S   Throttle      A D   Steer      G   Graphics".into(),
        }
    }
    pub(super) fn count(&self) -> String {
        format!("BEACONS     {} / {}", self.lit.len(), self.total)
    }
}

pub(super) fn locate(
    mut state: ResMut<Expedition>,
    arms: Query<&ChildOf, With<Arm>>,
    shores: Query<&Shore>,
) {
    state.keeper = arms.iter().next().map(ChildOf::parent);
    state.total = shores.iter().count();
}

// Built-in shores are always present. A streamed shore also needs a ready
// layer before the keeper can leave the boat.
type ShoreQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static Transform,
        Has<WorldCell>,
        Option<&'static CellState>,
    ),
    With<Shore>,
>;

// Once per input update, even when a slow presentation frame spans several
// fixed steps. ChildOf changes only on boarding and disembarking.
pub(super) fn interact(
    mut commands: Commands,
    keys: Res<ButtonInput<KeyCode>>,
    mut state: ResMut<Expedition>,
    mut helm: ResMut<Helm>,
    pilot: Query<Entity, With<Pilot>>,
    shores: ShoreQuery,
    mut window: ResMut<tileink_runtime::bevy_tileink::WindowScene>,
) {
    let (Some(keeper), Ok(ship)) = (state.keeper, pilot.single()) else {
        return;
    };
    if let Some(land) = state.island {
        if !keys.just_pressed(KeyCode::KeyE) {
            return;
        }
        if state.local.distance(PIER) < 3. {
            commands
                .entity(keeper)
                .insert((ChildOf(ship), Transform::from_xyz(0., 0.65, 0.12)));
            state.island = None;
        } else if state.local.distance(TOWER) < 8. && state.lit.insert(land.id) {
            commands.spawn((
                Beacon,
                Transform::from_xyz(0., 28., -17.),
                ChildOf(land.id),
                PointEmitter {
                    enabled: true,
                    color: [1., 0.64, 0.21],
                    intensity: 900.,
                    range: 40.,
                },
            ));
        }
        return;
    }
    state.dock = shores.iter().find_map(|(id, t, streamed, status)| {
        if streamed && !matches!(status, Some(CellState::Resident)) {
            return None;
        }
        let landing = Landing {
            id,
            center: t.translation,
            rotation: t.rotation,
        };
        (landing.at(PIER).xz().distance(helm.position) < 6.).then_some(landing)
    });
    if keys.just_pressed(KeyCode::KeyE)
        && let Some(land) = state.dock
    {
        helm.velocity = 0.;
        window.settings.ocean.wakes[0] = Default::default();
        state.island = Some(land);
        state.local = PIER;
        state.yaw = 0.;
        commands
            .entity(keeper)
            .remove::<ChildOf>()
            .insert(Transform::from_translation(land.at(PIER)).with_rotation(land.rotation));
    }
}

// Island-local collision matches the authored two rows of houses, the
// lighthouse foundation and the narrow plank landing of every rotated cell.
fn clear(p: Vec2) -> bool {
    (p.length() <= 29.6 || (p.x.abs() < 1.46 && (28.0..=36.45).contains(&p.y))) && unobstructed(p)
}
fn unobstructed(p: Vec2) -> bool {
    if p.distance(TOWER) < 5.5 {
        return false;
    }
    (0..7).all(|j| {
        let c = Vec2::new(-15. + 10. * (j % 4) as f32, 14. - 12. * (j / 4) as f32);
        (p - c).abs().max_element() > 4.05
    })
}
pub(super) fn walk(
    mut state: ResMut<Expedition>,
    keys: Res<ButtonInput<KeyCode>>,
    time: Res<Time<Fixed>>,
    mut transforms: Query<&mut Transform>,
    mut views: Query<&mut Orbit>,
) {
    let (Some(land), Some(keeper)) = (state.island, state.keeper) else {
        return;
    };
    let Ok(mut pose) = transforms.get_mut(keeper) else {
        return;
    };
    let axis = |a, b| (keys.pressed(a) as i32 - keys.pressed(b) as i32) as f32;
    let dt = time.delta_secs();
    state.yaw += axis(KeyCode::KeyA, KeyCode::KeyD) * dt * 2.2;
    let facing = Quat::from_rotation_y(state.yaw);
    let step = (facing * Vec3::NEG_Z).xz() * axis(KeyCode::KeyW, KeyCode::KeyS) * dt * 6.;
    for delta in [Vec2::X * step.x, Vec2::Y * step.y] {
        let candidate = state.local + delta;
        if clear(candidate) {
            state.local = candidate
        }
    }
    pose.translation = land.at(state.local);
    pose.rotation = land.rotation * facing;
    for mut view in &mut views {
        view.center = pose.translation + Vec3::Y * 1.55;
        view.yaw = state.yaw + land.yaw();
        view.pitch = 0.31;
        // Shorten the chase arm when turning away from a house or tower.
        let back = (facing * Vec3::Z).xz() * view.pitch.cos();
        view.distance = (1..=26)
            .map(|n| n as f32 * 0.2)
            .take_while(|d| unobstructed(state.local + back * *d))
            .last()
            .unwrap_or(0.32)
            .max(0.32);
    }
}

#[test]
fn foot_collision_respects_pier_houses_and_a_path_to_the_beacon() {
    assert!(clear(PIER));
    assert!(!clear(PIER + Vec2::X * 1.8));
    assert!(!clear(TOWER));
    assert!(!clear(Vec2::new(5., 14.)));
    assert!((-15..=35).all(|z| clear(Vec2::new(0., z as f32))));
}
