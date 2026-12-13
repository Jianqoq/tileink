//! The Bevy world owns every editable entity. The ordered handles are the
//! hierarchy traversal order and provide deterministic transparent draw ties.
//! Runtime Entity generations never escape to disk or become temporal IDs.
use crate::asset::Model;
use anyhow::{Result, ensure};
use bevy_app::App;
use bevy_ecs::prelude::*;
use bevy_transform::components::{GlobalTransform, Transform};
use glam::{Mat4, Quat, Vec3};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

pub use bevy_tileink::SceneObject;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Node {
    pub id: u32,
    /// Stable placement shared by a mesh and its joints, including siblings.
    #[serde(default)]
    pub placement: u32,
    pub source: usize,
    pub parent: Option<u32>,
    pub name: String,
    pub visible: bool,
    pub translation: [f32; 3],
    pub rotation: [f32; 4],
    pub scale: [f32; 3],
    #[serde(default)]
    pub components: super::components::Values,
}
impl Node {
    pub(crate) fn pose(&self) -> Transform {
        Transform {
            translation: self.translation.into(),
            rotation: Quat::from_array(self.rotation),
            scale: self.scale.into(),
        }
    }
}
pub(crate) fn validate(nodes: &[Node], model: &Model) -> Result<()> {
    ensure!(
        !nodes.is_empty() && nodes.len() <= 100_000,
        "expected between 1 and 100,000 entities"
    );
    let mut parents = HashMap::new();
    for n in nodes {
        ensure!(
            !n.name.trim().is_empty() && n.name.len() <= 1024 && n.source < model.nodes.len(),
            "invalid entity or mesh reference"
        );
        let local = n.pose();
        ensure!(local.rotation.is_normalized(), "invalid orientation");
        let parent = match n.parent {
            Some(id) => *parents
                .get(&id)
                .ok_or_else(|| anyhow::anyhow!("missing or cyclic parent"))?,
            None => Mat4::IDENTITY,
        };
        let global = parent * local.to_matrix();
        ensure!(
            global.is_finite() && global.inverse().is_finite(),
            "invalid transform"
        );
        ensure!(
            n.id != 0 && parents.insert(n.id, global).is_none(),
            "duplicate or invalid entity id"
        );
    }
    Ok(())
}

#[test]
fn preparing_an_editor_view_never_runs_game_systems() {
    let mut s = crate::studio::Studio::default();
    s.scene
        .app
        .add_systems(bevy_app::Update, || panic!("unexpected simulation tick"));
    s.prepare_view([800, 600]);
    s.focus(true);
}

#[derive(Component)]
struct Placement(u32);
pub struct Scene {
    pub(crate) app: App,
    pub(super) catalog: super::Components,
    pub(super) extraction_dirty: bool,
    order: Vec<Entity>,
    indices: HashMap<Entity, usize>,
}
impl Scene {
    pub fn new(model: &Model) -> Self {
        Self::with_catalog(model, super::Components::editor())
    }
    pub fn with_catalog(model: &Model, catalog: super::Components) -> Self {
        let mut scene = Self::empty(catalog);
        for (index, node) in model.nodes.iter().enumerate() {
            scene.spawn(
                SceneObject {
                    id: (index + 1) as u32,
                    source: index,
                    visible: true,
                },
                1,
                &node.name,
                Transform::from_matrix(node.local),
                node.parent,
            );
        }
        scene.update();
        scene
    }
    pub(crate) fn empty(catalog: super::Components) -> Self {
        let mut app = App::new();
        app.insert_resource(catalog.types.clone());
        app.add_plugins(bevy_tileink::TileinkPlugin);
        Self {
            app,
            catalog,
            extraction_dirty: true,
            order: Vec::new(),
            indices: HashMap::new(),
        }
    }
    pub(super) fn spawn(
        &mut self,
        data: SceneObject,
        placement: u32,
        name: &str,
        local: Transform,
        parent: Option<usize>,
    ) {
        self.extraction_dirty = true;
        let mut entity = self.app.world_mut().spawn((
            data,
            Placement(placement),
            Name::new(name.to_owned()),
            local,
        ));
        if let Some(index) = parent {
            entity.insert(ChildOf(self.order[index]));
        }
        let id = entity.id();
        self.indices.insert(id, self.order.len());
        self.order.push(id);
    }
    pub fn world(&self) -> &World {
        self.app.world()
    }
    pub fn entity(&self, i: usize) -> Entity {
        self.order[i]
    }
    pub fn len(&self) -> usize {
        self.order.len()
    }
    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }
    pub fn object(&self, i: usize) -> &SceneObject {
        self.world()
            .get::<SceneObject>(self.order[i])
            .expect("editable node")
    }
    pub(crate) fn placement(&self, i: usize) -> u32 {
        self.world().get::<Placement>(self.entity(i)).unwrap().0
    }
    pub fn name(&self, i: usize) -> &str {
        self.world()
            .get::<Name>(self.order[i])
            .expect("named node")
            .as_str()
    }
    pub fn parent(&self, i: usize) -> Option<usize> {
        self.world()
            .get::<ChildOf>(self.order[i])
            .map(|p| self.indices[&p.parent()])
    }
    pub fn pose(&self, i: usize) -> Transform {
        *self
            .world()
            .get::<Transform>(self.order[i])
            .expect("local transform")
    }
    pub fn set_pose(&mut self, i: usize, pose: Transform) {
        self.extraction_dirty = true;
        *self
            .app
            .world_mut()
            .get_mut::<Transform>(self.order[i])
            .expect("local transform") = pose;
    }
    pub fn rename(&mut self, i: usize, name: &str) {
        let id = self.entity(i);
        self.app
            .world_mut()
            .entity_mut(id)
            .insert(Name::new(name.to_owned()));
    }
    pub fn toggle(&mut self, i: usize) {
        self.extraction_dirty = true;
        let mut data = self
            .app
            .world_mut()
            .get_mut::<SceneObject>(self.order[i])
            .expect("editable node");
        data.visible = !data.visible;
    }
    pub fn update(&mut self) {
        // Synchronize edited transforms without ticking Update, Startup or
        // gameplay. Picking, overlays and GPU recording may read the same pose.
        if std::mem::take(&mut self.extraction_dirty) {
            self.app.world_mut().run_schedule(bevy_app::PostUpdate);
            self.app.world_mut().clear_trackers();
        }
    }
    pub fn global(&self, i: usize) -> Mat4 {
        self.world()
            .get::<GlobalTransform>(self.entity(i))
            .expect("propagated transform")
            .to_matrix()
    }
    pub fn matrices(&self) -> Vec<Mat4> {
        self.order
            .iter()
            .map(|&id| {
                self.world()
                    .get::<GlobalTransform>(id)
                    .expect("propagated transform")
                    .to_matrix()
            })
            .collect()
    }
    pub fn visibility(&self) -> Vec<bool> {
        let mut visible = Vec::with_capacity(self.len());
        for i in 0..self.len() {
            visible.push(self.object(i).visible && self.parent(i).is_none_or(|p| visible[p]));
        }
        visible
    }
    pub fn snapshot(&self) -> Vec<Node> {
        (0..self.len())
            .map(|i| {
                let data = self.object(i);
                let pose = self.pose(i);
                Node {
                    id: data.id,
                    placement: self.placement(i),
                    source: data.source,
                    name: self.name(i).to_owned(),
                    parent: self.parent(i).map(|p| self.object(p).id),
                    visible: data.visible,
                    translation: pose.translation.to_array(),
                    rotation: pose.rotation.to_array(),
                    scale: pose.scale.to_array(),
                    components: self.components(i),
                }
            })
            .collect()
    }
    // Reconcile by stable document ID. Editing transforms and materials preserves
    // unaffected ECS entities and their change tracking, even across undo/redo.
    pub(crate) fn restore(&mut self, nodes: &[Node]) {
        self.extraction_dirty = true;
        let mut existing: HashMap<_, _> = (0..self.len())
            .map(|i| (self.object(i).id, self.entity(i)))
            .collect();
        let ids: HashSet<_> = nodes.iter().map(|n| n.id).collect();
        // Disconnect first so a reparented descendant survives removal of its old root.
        let world = self.app.world_mut();
        for &id in &self.order {
            world.entity_mut(id).remove::<ChildOf>();
        }
        for (key, &entity) in &existing {
            if !ids.contains(key) {
                world.despawn(entity);
            }
        }
        self.indices.clear();
        self.order.clear();
        let mut resolved = HashMap::new();
        for n in nodes {
            let entity = existing
                .remove(&n.id)
                .unwrap_or_else(|| world.spawn_empty().id());
            let mut e = world.entity_mut(entity);
            e.insert((
                Name::new(n.name.clone()),
                SceneObject {
                    id: n.id,
                    source: n.source,
                    visible: n.visible,
                },
                n.pose(),
                Placement(n.placement),
            ));
            self.catalog.restore(&mut e, &n.components);
            if let Some(parent) = n.parent {
                e.insert(ChildOf(resolved[&parent]));
            }
            self.indices.insert(entity, self.order.len());
            self.order.push(entity);
            resolved.insert(n.id, entity);
        }
        self.update();
    }

    /// Clone a subtree with new temporal identities while sharing mesh assets.
    pub fn duplicate(&mut self, index: usize, offset: Vec3) -> Result<usize> {
        ensure!(index < self.len(), "entity does not exist");
        let mut nodes = self.snapshot();
        let mut next = nodes.iter().map(|n| n.id).max().unwrap_or(0);
        let mut remap = HashMap::new();
        let mut groups = HashMap::new();
        let count = nodes.len();
        for i in index..count {
            let mut node = nodes[i].clone();
            if i == index {
                node.translation = (Vec3::from(node.translation) + offset).to_array();
                node.name.push_str(" copy");
            } else if let Some(id) = node.parent.and_then(|p| remap.get(&p).copied()) {
                node.parent = Some(id);
            } else {
                continue;
            }
            ensure!(
                nodes.len() < 100_000 && node.name.len() <= 1024,
                "entity limit reached"
            );
            next = next
                .checked_add(1)
                .ok_or_else(|| anyhow::anyhow!("scene IDs exhausted"))?;
            remap.insert(node.id, next);
            node.id = next;
            node.placement = *groups.entry(node.placement).or_insert(next);
            nodes.push(node);
        }
        self.restore(&nodes);
        Ok(count)
    }
    pub fn remove(&mut self, index: usize) -> Result<usize> {
        ensure!(index < self.len(), "entity does not exist");
        let mut nodes = self.snapshot();
        let mut removed = HashSet::from([nodes[index].id]);
        nodes.retain(|n| {
            if removed.contains(&n.id) || n.parent.is_some_and(|p| removed.contains(&p)) {
                removed.insert(n.id);
                false
            } else {
                true
            }
        });
        ensure!(!nodes.is_empty(), "Keep at least one root in the scene");
        self.restore(&nodes);
        Ok(index.min(nodes.len() - 1))
    }
}
