//! Persistent shore anchors own gameplay. Streaming a proxy or evicting
//! the detailed village cannot despawn the pilot or reset a lit beacon.
use super::*;
use tileink_runtime::editor::partition::{CellState, WorldCell};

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
    wading: bool,
    step_down: bool,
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
            Some(_) if self.wading => "Space   Return to pier".into(),
            Some(_) if self.local.distance(PIER) < 3. => {
                "E   Board launch      /      W   Walk inland      /      Space   Wade".into()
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
        if keys.just_pressed(KeyCode::Space) && state.local.distance(PIER) < 4.5 {
            state.step_down = true;
        }
        if !keys.just_pressed(KeyCode::KeyE) || state.wading {
            return;
        }
        if state.local.distance(PIER) < 3. {
            commands
                .entity(keeper)
                .insert((ChildOf(ship), Transform::from_xyz(0., 0.65, 0.12)));
            state.step_down = false;
            state.island = None;
            state.wading = false;
            window.settings.ocean.coast.contacts = Default::default();
        } else if state.local.distance(TOWER) < 8. {
            state.lit.insert(land.id);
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
        window.settings.ocean.coast.contacts = Default::default();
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
    mut window: ResMut<tileink_runtime::bevy_tileink::WindowScene>,
    feedback: Res<water::WaterFeedback>,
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
    let ocean = &mut window.settings.ocean;
    if state.step_down {
        state.step_down = false;
        state.wading = !state.wading;
        // Keep the full footprint beyond the posts, inside the wet shelf.
        state.local = if state.wading {
            Vec2::new(3.1, 35.44)
        } else {
            PIER
        };
        state.yaw = 0.;
    }
    let last = pose.translation;
    let speed = if state.wading { 2.2 } else { 6. };
    let step = (facing * Vec3::NEG_Z).xz() * axis(KeyCode::KeyW, KeyCode::KeyS) * dt * speed;
    for delta in [Vec2::X * step.x, Vec2::Y * step.y] {
        let candidate = state.local + delta;
        if state.wading {
            let mut next = candidate;
            next.x = next.x.clamp(3.1, 3.9);
            next.y = next.y.clamp(35.40, 35.94);
            state.local = next;
        } else if clear(candidate) {
            state.local = candidate
        }
    }
    pose.translation = land.at(state.local);
    pose.rotation = land.rotation * facing;
    ocean.coast.contacts = Default::default();
    if state.wading {
        let at = pose.translation.xz();
        let level = feedback
            .0
            .filter(|f| Vec2::from(f.centers[0]).distance(at) < 0.9)
            .map_or(ocean.level, |f| {
                (f.water[0].height + f.water[1].height) * 0.5
            });
        pose.translation.y = level.clamp(ocean.level - 0.3, ocean.level + 0.3) - 0.22;
        let velocity = (at - last.xz()) / dt.max(0.001);
        let velocity = if velocity.length() < 4. {
            velocity
        } else {
            Vec2::ZERO
        };
        let cycle = time.elapsed_secs() * 9.;
        for (i, side) in [-1., 1.].into_iter().enumerate() {
            let foot = pose.translation
                + pose.rotation * Vec3::new(0.22 * side, 0., cycle.sin() * 0.16 * side);
            ocean.coast.contacts[i] = tileink::scene3d::pbr::WaterContact {
                center: foot.xz().to_array(),
                radius: 0.24,
                bottom: foot.y,
                velocity: [
                    velocity.x,
                    cycle.cos() * side * velocity.length() * 0.6,
                    velocity.y,
                ],
                resistance: 1.,
            };
        }
    }
    for mut view in &mut views {
        view.center = pose.translation + Vec3::Y * 1.55;
        view.yaw = state.yaw + land.yaw();
        view.pitch = 0.31;
        if state.wading {
            view.yaw = land.yaw() + 0.52;
            view.center.y -= 0.45;
            view.pitch = 0.52;
            view.distance = 4.8;
            continue;
        }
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
