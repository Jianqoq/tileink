//! A reactive selector rechecks higher priority guards every fixed tick.
//! A trace records every visited node, including failed conditions. The same
//! tree and status model can be reused by a project's custom action runner.
use super::{Disc, NavMesh};
use crate::studio::Studio;
use anyhow::{Result, ensure};
use bevy_app::{App, FixedUpdate};
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use bevy_time::{Fixed, Time};
use bevy_transform::components::Transform;
use glam::{Vec2, Vec3, Vec3Swizzles};
use std::{collections::BTreeMap, sync::Arc};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Success,
    Failure,
    Running,
}
#[derive(Clone, Debug)]
pub enum Brain<A> {
    Sequence(&'static str, Vec<Self>),
    Selector(&'static str, Vec<Self>),
    Action(&'static str, A),
}
#[derive(Clone, Debug)]
pub struct Trace {
    pub depth: usize,
    pub name: &'static str,
    pub result: Decision,
}
impl<A> Brain<A> {
    pub fn tick(&self, run: &mut impl FnMut(&A) -> Decision, trace: &mut Vec<Trace>) -> Decision {
        trace.clear();
        self.evaluate(0, run, trace)
    }
    fn evaluate(
        &self,
        depth: usize,
        run: &mut impl FnMut(&A) -> Decision,
        trace: &mut Vec<Trace>,
    ) -> Decision {
        let entry = trace.len();
        let name = match self {
            Self::Action(s, _) | Self::Sequence(s, _) | Self::Selector(s, _) => *s,
        };
        trace.push(Trace {
            depth,
            name,
            result: Decision::Running,
        });
        let result = match self {
            Self::Action(_, a) => run(a),
            Self::Selector(_, nodes) | Self::Sequence(_, nodes) => {
                let pass = if matches!(self, Self::Selector(..)) {
                    Decision::Failure
                } else {
                    Decision::Success
                };
                nodes
                    .iter()
                    .map(|n| n.evaluate(depth + 1, run, trace))
                    .find(|&r| r != pass)
                    .unwrap_or(pass)
            }
        };
        trace[entry].result = result;
        result
    }
}
#[derive(Component, Reflect, Clone, Copy)]
#[reflect(Component)]
pub struct WalkSurface {
    pub slope: f32,
    pub clearance: f32,
}
impl Default for WalkSurface {
    fn default() -> Self {
        Self {
            slope: 42.,
            clearance: 0.24,
        }
    }
}
#[derive(Component, Reflect, Clone, Copy)]
#[reflect(Component)]
pub struct Walker {
    pub surface: u32,
    pub target: [f32; 2],
    pub speed: f32,
    pub offset: f32,
    pub active: bool,
}
impl Default for Walker {
    fn default() -> Self {
        Self {
            surface: 0,
            target: [0.; 2],
            speed: 2.,
            offset: 0.,
            active: true,
        }
    }
}
#[derive(Component, Reflect, Clone, Copy)]
#[reflect(Component)]
pub struct Obstacle {
    pub radius: f32,
}
impl Default for Obstacle {
    fn default() -> Self {
        Self { radius: 0.7 }
    }
}
#[derive(Resource, Default)]
pub struct Navigation(pub BTreeMap<u32, NavMesh>);
#[derive(Default)]
pub struct AgentTrace {
    pub nodes: Vec<Trace>,
    pub path: Vec<Vec2>,
    pub surface: u32,
}
#[derive(Resource, Default)]
pub struct TraceLog(pub BTreeMap<Entity, AgentTrace>);
impl Studio {
    pub fn bake_navigation(&self, i: usize, settings: WalkSurface) -> Result<NavMesh> {
        let terrain = self
            .terrain(i)
            .ok_or_else(|| anyhow::anyhow!("navigation needs a terrain"))?;
        let world = self.scene.global(i);
        let origin = world.w_axis.truncate();
        ensure!(
            glam::Mat4::from_translation(origin).abs_diff_eq(world, 1e-5),
            "navigation needs an unrotated, unscaled terrain"
        );
        NavMesh::bake(
            Arc::new(terrain.clone()),
            origin,
            settings.slope,
            settings.clearance,
        )
    }
}
pub(crate) fn install(app: &mut App, s: &Studio) {
    let mut nav = Navigation::default();
    for i in 0..s.scene.len() {
        if let Some(&settings) = s.scene.world().get::<WalkSurface>(s.scene.entity(i))
            && let Ok(mesh) = s.bake_navigation(i, settings)
        {
            nav.0.insert(s.scene.object(i).id, mesh);
        }
    }
    app.insert_resource(nav)
        .init_resource::<TraceLog>()
        .add_systems(FixedUpdate, follow);
}
enum Task {
    Enabled,
    AtGoal,
    Seek,
    Idle,
}
fn tree() -> Brain<Task> {
    use Brain::*;
    Selector(
        "Destination",
        vec![
            Sequence(
                "Navigate",
                vec![
                    Action("Enabled", Task::Enabled),
                    Selector(
                        "Progress",
                        vec![
                            Action("Arrived", Task::AtGoal),
                            Action("Follow path", Task::Seek),
                        ],
                    ),
                ],
            ),
            Action("Wait", Task::Idle),
        ],
    )
}
type Agents<'w, 's> = Query<
    'w,
    's,
    (Entity, &'static Walker, &'static mut Transform),
    (Without<ChildOf>, Without<Obstacle>),
>;
fn follow(
    time: Res<Time<Fixed>>,
    nav: Res<Navigation>,
    mut agents: Agents,
    obstacles: Query<(&Obstacle, &Transform), Without<ChildOf>>,
    mut log: ResMut<TraceLog>,
    mut logic: Local<Option<Brain<Task>>>,
) {
    let tree = logic.get_or_insert_with(tree);
    log.0.retain(|e, _| agents.contains(*e));
    if agents.is_empty() {
        return;
    }
    let avoid = obstacles
        .iter()
        .filter(|(b, _)| b.radius > 0.)
        .map(|(b, t)| Disc {
            center: t.translation.xz(),
            radius: b.radius,
        })
        .collect::<Vec<_>>();
    for (entity, agent, mut pose) in &mut agents {
        let p = pose.translation.xz();
        let target = Vec2::from(agent.target);
        let trace = log.0.entry(entity).or_default();
        let surface = if agent.surface == 0 {
            nav.0
                .iter()
                .find(|(_, m)| m.ground(p).is_some())
                .map(|(k, _)| *k)
                .unwrap_or(0)
        } else {
            agent.surface
        };
        if trace.surface != surface || !agent.active || p.distance(target) < 0.001 {
            trace.path.clear();
        }
        trace.surface = surface;
        let yes = |ok| {
            if ok {
                Decision::Success
            } else {
                Decision::Failure
            }
        };
        tree.tick(
            &mut |task| match task {
                Task::Enabled => yes(agent.active && nav.0.contains_key(&surface)),
                Task::AtGoal => yes(p.distance(target) < 0.001),
                Task::Idle => Decision::Running,
                Task::Seek => {
                    let mesh = &nav.0[&surface];
                    if trace.path.last() != Some(&target)
                        || trace
                            .path
                            .first()
                            .is_none_or(|&goal| !mesh.clear(p, goal, &avoid))
                    {
                        let Some(path) = mesh.path(p, target, &avoid) else {
                            trace.path.clear();
                            return Decision::Failure;
                        };
                        trace.path = path[1..].to_vec();
                    }
                    let Some(&goal) = trace.path.first() else {
                        return Decision::Failure;
                    };
                    let d = goal - p;
                    let step = agent.speed * time.delta_secs();
                    let next = if d.length() <= step {
                        trace.path.remove(0);
                        goal
                    } else {
                        p + d.normalize_or_zero() * step
                    };
                    if !mesh.clear(p, next, &avoid) {
                        return Decision::Failure;
                    }
                    let Some(ground) = mesh.ground(next) else {
                        return Decision::Failure;
                    };
                    pose.translation = ground + Vec3::Y * agent.offset;
                    if d.length_squared() > 1e-6 {
                        pose.rotation = glam::Quat::from_rotation_y((-d.x).atan2(-d.y));
                    }
                    Decision::Running
                }
            },
            &mut trace.nodes,
        );
    }
}
#[test]
fn selector_reports_blocked_actions_and_short_circuits() {
    let tree = tree();
    let mut trace = vec![];
    tree.tick(
        &mut |t| {
            if matches!(t, Task::Enabled) {
                Decision::Success
            } else {
                Decision::Failure
            }
        },
        &mut trace,
    );
    assert_eq!(trace.last().unwrap().name, "Wait");
    tree.tick(&mut |_| Decision::Success, &mut trace);
    assert_eq!(trace.last().unwrap().name, "Arrived");
    assert_eq!(trace[0].result, Decision::Success);
}
