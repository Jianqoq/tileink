//! Geometry and texture indices stay local, even when a neighbor leaves.
//! Only the segment selector changes and GPU motion identities stay stable.
use super::{CellMember, CellState, Entity, PreparedLayer, Request, World, WorldCell};
use crate::asset::{Model, SharedModel};
use anyhow::{Context, Result, ensure};
use bevy_ecs::prelude::{ChildOf, Name};
use bevy_reflect::TypePath;
use bevy_tileink::{MaterialOverride, SceneObject};
use std::{collections::HashMap, sync::Arc};

/// A resident HLOD is immutable until its last placement leaves. Keep
/// authored nodes with the render data so a new placement never mixes
/// different generations of the same scene.
pub(super) struct Layer {
    pub model: SharedModel,
    nodes: Vec<super::super::Node>,
    catalog: super::Components,
}
impl Layer {
    pub fn decode(data: PreparedLayer) -> Result<Self> {
        let loaded = data.loaded;
        let snapshot = loaded.snapshot.context("missing cell scene")?;
        let mut model = loaded.model.into_owned();
        ensure!(
            snapshot
                .nodes
                .iter()
                .all(|n| !n.components.contains_key(WorldCell::type_path())),
            "a streamed cell cannot contain more cell anchors"
        );
        super::super::layer::restore_materials(
            &mut model.materials,
            snapshot.materials,
            &snapshot.defaults,
            |_| {},
        );
        Ok(Self {
            model: model.into(),
            nodes: snapshot.nodes,
            catalog: loaded.catalog,
        })
    }
}

pub(super) struct Resident {
    pub request: Request,
    anchor: Entity,
    pub layer: Arc<Layer>,
    members: Vec<Entity>,
    players: Vec<Entity>,
    pub bytes: u64,
}

impl Resident {
    // A texture-tier change can split an Arc shared by many anchors.
    // Account for the exact post-swap table before mutating any live entity.
    pub(super) fn check_capacity<'a>(
        layer: &Arc<Layer>,
        base: &Model,
        others: impl Iterator<Item = &'a Self>,
    ) -> Result<()> {
        let model = &layer.model;
        let mut count = model.nodes.len() + 1 + base.nodes.len();
        let mut materials = base.materials.len();
        let mut counted = std::collections::HashSet::from([Arc::as_ptr(layer)]);
        materials += model.materials.len();
        for r in others {
            count += 1 + r.layer.model.nodes.len();
            if counted.insert(Arc::as_ptr(&r.layer)) {
                materials += r.layer.model.materials.len();
            }
        }
        let capacity = tileink::scene3d::pbr::MAX_MATERIALS;
        ensure!(
            count < 100_000 && materials <= capacity,
            "world cell exceeds model capacity"
        );
        Ok(())
    }
    pub(super) fn prepare(
        w: &mut World,
        anchor: Entity,
        request: Request,
        layer: Arc<Layer>,
    ) -> Result<Self> {
        let model = &layer.model;
        let last = w
            .query::<&SceneObject>()
            .iter(w)
            .map(|o| o.id)
            .max()
            .unwrap_or(0);
        last.checked_add(layer.nodes.len() as u32)
            .context("cell identities exhausted")?;
        let mut entities = HashMap::new();
        let mut actors = vec![];
        let mut members = vec![];
        for (i, n) in layer.nodes.iter().enumerate() {
            let mut e = w.spawn((
                CellMember(anchor),
                Name::new(n.name.clone()),
                n.pose(),
                SceneObject {
                    id: last + 1 + i as u32,
                    visible: n.visible,
                    source: n.source,
                },
            ));
            layer.catalog.restore(&mut e, &n.components);
            if let Some(m) = n.material {
                e.insert(MaterialOverride(m));
            }
            e.insert(ChildOf(n.parent.map_or(anchor, |parent| entities[&parent])));
            let id = e.id();
            entities.insert(n.id, id);
            members.push(id);
            actors.push((n.placement, n.source, id));
        }
        let players = crate::animation::bind_cell(w, model, &actors);
        w.entity_mut(anchor).insert(CellState::Resident);
        Ok(Self {
            request,
            anchor,
            bytes: super::budget::estimate(model),
            layer,
            members,
            players,
        })
    }
    pub(super) fn replace_textures(&mut self, next: Request, layer: Arc<Layer>) -> Result<()> {
        let model = &layer.model;
        ensure!(
            model.materials.len() == self.layer.model.materials.len()
                && model.nodes.len() == self.layer.model.nodes.len()
                && model
                    .nodes
                    .iter()
                    .zip(&self.layer.model.nodes)
                    .all(|(a, b)| a.primitives == b.primitives && a.parent == b.parent)
                && model.primitives.len() == self.layer.model.primitives.len(),
            "cell changed during mip streaming"
        );
        self.bytes = super::budget::estimate(model);
        self.layer = layer;
        self.request = next;
        Ok(())
    }
    pub(super) fn select(&self, w: &mut World, slot: usize) {
        for &entity in &self.members {
            if let Ok(mut e) = w.get_entity_mut(entity)
                && e.get::<bevy_tileink::ModelSegment>()
                    .is_none_or(|s| s.0 != slot)
            {
                e.insert(bevy_tileink::ModelSegment(slot));
            }
        }
    }
    pub(super) fn release(&self, w: &mut World) {
        for &e in &self.players {
            let _ = w.try_despawn(e);
        }
        for &id in self.members.iter().rev() {
            let _ = w.try_despawn(id);
        }
        if let Ok(mut e) = w.get_entity_mut(self.anchor) {
            e.remove::<CellState>();
        }
    }
}
