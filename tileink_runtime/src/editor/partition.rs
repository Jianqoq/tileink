//! The editor owns anchors, the running Bevy World owns transient contents.
//! Decoding runs on workers. Only the owner thread commits entities and the
//! matching segment directory, so extraction cannot observe stale mesh indices.
mod budget;
mod resident;
use super::{Components, PreparedLayer, Studio};
use crate::{asset::SharedModel, camera::Orbit};
use bevy_asset::{Assets, Handle};
use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use bevy_tileink::{RenderFrame, WindowScene};
use bevy_transform::components::GlobalTransform;
pub use budget::StreamBudget;
use glam::Vec3;
use resident::Resident;
use std::{collections::BTreeMap, path::PathBuf, thread::JoinHandle};

/// Axis-aligned bounds around an anchor, in world units. Contents inherit
/// the anchor's full transform. Empty paths leave a new anchor inactive.
#[derive(Component, Reflect, Clone, Debug)]
#[reflect(Component)]
pub struct WorldCell {
    pub scene: String,
    pub half_size: [f32; 3],
    pub preload: f32,
    pub margin: f32,
}
impl Default for WorldCell {
    fn default() -> Self {
        Self {
            scene: String::new(),
            half_size: [16.; 3],
            preload: 8.,
            margin: 4.,
        }
    }
}
impl WorldCell {
    pub(super) fn valid(&self) -> bool {
        self.half_size.iter().all(|v| v.is_finite() && *v > 0.)
            && self.preload.is_finite()
            && self.preload >= 0.
            && self.margin.is_finite()
            && self.margin >= 0.
    }
    fn near(&self, delta: Vec3, resident: bool) -> bool {
        let d = (delta.abs() - Vec3::from(self.half_size)).max(Vec3::ZERO);
        d.length() <= self.preload + if resident { self.margin } else { 0. }
    }
}
/// Games can stream around a character independently of camera movement.
#[derive(Resource, Debug, Clone, Copy)]
pub struct StreamOrigin(pub Vec3);
/// Diagnostics belong to the anchor and survive a failed read until retry.
#[derive(Component, Debug, PartialEq, Eq, Clone)]
pub enum CellState {
    Loading,
    Resident,
    WaitingForBudget,
    Failed(String),
}
#[derive(Component)]
pub struct CellMember(pub Entity);
struct Job {
    path: PathBuf,
    task: JoinHandle<anyhow::Result<PreparedLayer>>,
}
#[derive(Resource)]
struct Grid {
    root: PathBuf,
    catalog: Components,
    fallback: Vec3,
    base: Handle<SharedModel>,
    costs: BTreeMap<Entity, (PathBuf, u64)>,
    live: BTreeMap<Entity, Resident>,
    jobs: BTreeMap<Entity, Job>,
    failed: BTreeMap<Entity, PathBuf>,
}
pub(crate) fn install(app: &mut bevy_app::App, s: &Studio, base: Handle<SharedModel>) {
    let root = s
        .path
        .as_deref()
        .and_then(|p| p.parent())
        .unwrap_or_else(|| std::path::Path::new("."))
        .to_owned();
    app.init_resource::<StreamBudget>()
        .insert_resource(Grid {
            root,
            catalog: s.scene.catalog().clone(),
            fallback: s
                .game_camera()
                .view(Vec3::Y)
                .camera
                .inverse()
                .w_axis
                .truncate(),
            base,
            costs: Default::default(),
            live: BTreeMap::new(),
            jobs: BTreeMap::new(),
            failed: BTreeMap::new(),
        })
        .add_systems(bevy_app::PreUpdate, tick);
}
fn center(w: &mut World, fallback: Vec3) -> Vec3 {
    if let Some(origin) = w.get_resource::<StreamOrigin>() {
        return origin.0;
    }
    if let Some(view) = w.resource::<RenderFrame>().native_camera {
        return view.camera.inverse().w_axis.truncate();
    }
    w.query::<&Orbit>().single(w).map_or(fallback, |c| {
        c.view(Vec3::Y).camera.inverse().w_axis.truncate()
    })
}
fn tick(w: &mut World) {
    w.resource_scope(|w, mut grid: Mut<Grid>| {
        // Detaching a window leaves its model handle valid. Keep the
        // matching residency ledger until a different model replaces it.
        let Some(active) = w.get_resource::<WindowScene>() else {
            return;
        };
        if active.model != grid.base {
            // A gameplay system replaced its model. Never publish over it.
            for (_, r) in std::mem::take(&mut grid.live) {
                r.release(w);
            }
            if !w.resource::<RenderFrame>().segments.is_empty() {
                grid.publish(w);
            }
            // Detached workers only own decoded data. Drop their handles
            // and diagnostics when switching to an independent world.
            let stale: Vec<_> = grid
                .jobs
                .keys()
                .chain(grid.failed.keys())
                .chain(grid.costs.keys())
                .copied()
                .collect();
            for id in stale {
                if let Ok(mut anchor) = w.get_entity_mut(id) {
                    anchor.remove::<CellState>();
                }
            }
            grid.jobs.clear();
            grid.failed.clear();
            grid.costs.clear();
            return;
        }
        if grid.live.is_empty()
            && grid.failed.is_empty()
            && grid.costs.is_empty()
            && grid.jobs.is_empty()
            && w.query::<&WorldCell>().iter(w).next().is_none()
        {
            return;
        }
        let origin = center(w, grid.fallback);
        let mut wanted = BTreeMap::new();
        for (id, cell, transform) in w.query::<(Entity, &WorldCell, &GlobalTransform)>().iter(w) {
            if !cell.scene.is_empty()
                && cell.valid()
                && cell.near(
                    origin - transform.translation(),
                    grid.live.contains_key(&id) || grid.jobs.contains_key(&id),
                )
            {
                wanted.insert(id, grid.root.join(&cell.scene));
            }
        }
        grid.costs.retain(|id, (path, _)| {
            if wanted.get(id) == Some(path) {
                return true;
            }
            if let Ok(mut e) = w.get_entity_mut(*id) {
                e.remove::<CellState>();
            }
            false
        });
        let mut priority: Vec<_> = wanted.keys().copied().collect();
        priority.sort_by_key(|&id| {
            let distance = w
                .get::<GlobalTransform>(id)
                .map_or(f32::INFINITY, |t| t.translation().distance_squared(origin));
            (distance.to_bits(), id)
        });
        grid.poll(w, &wanted, &priority);
    });
}
impl Grid {
    fn fail(&mut self, w: &mut World, id: Entity, path: PathBuf, error: String) {
        self.costs.remove(&id);
        self.failed.insert(id, path);
        w.entity_mut(id).insert(CellState::Failed(error));
    }
    fn poll(&mut self, w: &mut World, wanted: &BTreeMap<Entity, PathBuf>, priority: &[Entity]) {
        let limit = w.resource::<StreamBudget>().limit_bytes;
        let mut left = limit;
        let mut blocked = std::collections::BTreeSet::new();
        for &id in priority {
            if let Some((_, bytes)) = self.costs.get(&id) {
                if *bytes > left {
                    blocked.insert(id);
                } else {
                    left -= *bytes;
                }
            }
        }
        let mut changed = false;
        self.live.retain(|id, r| {
            if !blocked.contains(id) && wanted.get(id) == Some(&r.path) {
                return true;
            }
            changed = true;
            r.release(w);
            false
        });
        self.failed.retain(|id, path| {
            if wanted.get(id) == Some(path) {
                return true;
            }
            if let Ok(mut e) = w.get_entity_mut(*id) {
                e.remove::<CellState>();
            }
            false
        });
        let Some(base) = w.resource::<Assets<SharedModel>>().get(&self.base).cloned() else {
            return;
        };
        let mut used: u64 = self.live.values().map(|r| r.bytes).sum();
        for &id in priority {
            if blocked.contains(&id) && w.get::<CellState>(id) != Some(&CellState::WaitingForBudget)
            {
                w.entity_mut(id).insert(CellState::WaitingForBudget);
            }
        }
        let mut finished: Vec<_> = self
            .jobs
            .iter()
            .filter_map(|(&id, j)| j.task.is_finished().then_some(id))
            .collect();
        finished.sort_by_key(|id| priority.iter().position(|p| p == id));
        for id in finished {
            let job = self.jobs.remove(&id).unwrap();
            if wanted.get(&id) != Some(&job.path) {
                if let Ok(mut e) = w.get_entity_mut(id) {
                    e.remove::<CellState>();
                }
                continue;
            }
            let result = job
                .task
                .join()
                .unwrap_or_else(|_| Err(anyhow::anyhow!("cell worker stopped")));
            let data = match result {
                Ok(data) => data,
                Err(e) => {
                    self.fail(w, id, job.path, e.to_string());
                    continue;
                }
            };
            let bytes = budget::estimate(&data.loaded.model);
            self.costs.insert(id, (job.path.clone(), bytes));
            if bytes > limit.saturating_sub(used) || blocked.contains(&id) {
                w.entity_mut(id).insert(CellState::WaitingForBudget);
                continue;
            }
            let result =
                Resident::prepare(w, id, job.path.clone(), data, &base, self.live.values());
            match result {
                Ok(r) => {
                    used += r.bytes;
                    self.live.insert(id, r);
                    changed = true;
                }
                Err(e) => self.fail(w, id, job.path, e.to_string()),
            }
        }
        for &id in priority {
            let path = &wanted[&id];
            if self.jobs.len() >= 2 {
                break;
            }
            if blocked.contains(&id)
                || self.live.contains_key(&id)
                || self.jobs.contains_key(&id)
                || self.failed.contains_key(&id)
            {
                continue;
            }
            match PreparedLayer::start(path.clone(), self.catalog.clone()) {
                Ok(task) => {
                    self.jobs.insert(
                        id,
                        Job {
                            path: path.clone(),
                            task,
                        },
                    );
                    w.entity_mut(id).insert(CellState::Loading);
                }
                Err(e) => self.fail(w, id, path.clone(), e.to_string()),
            }
        }
        if changed {
            self.publish(w);
        }
    }
    fn publish(&self, w: &mut World) {
        for (slot, r) in self.live.values().enumerate() {
            r.select(w, slot);
        }
        w.resource_mut::<RenderFrame>().segments =
            self.live.values().map(|r| r.model.clone()).collect();
        w.resource_mut::<StreamBudget>().used = self.live.values().map(|r| r.bytes).sum();
    }
}
