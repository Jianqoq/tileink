//! Geometry and texture indices stay local, even when a neighbor leaves.
//! Only the segment selector changes and GPU motion identities stay stable.
use super::{CellMember, CellState, Entity, PathBuf, PreparedLayer, World, WorldCell};
use crate::asset::{Model, SharedModel};
use anyhow::{Context, Result, ensure};
use bevy_ecs::prelude::{ChildOf, Name};
use bevy_reflect::TypePath;
use bevy_tileink::{MaterialOverride, SceneObject};
use std::collections::HashMap;
pub(super) struct Resident {
    pub path: PathBuf,
    anchor: Entity,
    pub model: SharedModel,
    members: Vec<Entity>,
    players: Vec<Entity>,
    pub bytes: u64,
}

impl Resident {
    pub(super) fn prepare<'a>(
        w: &mut World,
        anchor: Entity,
        path: PathBuf,
        data: PreparedLayer,
        base: &Model,
        others: impl Iterator<Item = &'a Self>,
    ) -> Result<Self> {
        let loaded = data.loaded;
        let snapshot = loaded.snapshot.context("missing cell scene")?;
        let mut model = loaded.model.into_owned();
        let mut count = model.nodes.len() + 1 + base.nodes.len();
        let mut materials = model.materials.len() + base.materials.len();
        for r in others {
            count += 1 + r.model.nodes.len();
            materials += r.model.materials.len();
        }
        let capacity = w
            .resource::<bevy_tileink::RenderFrame>()
            .baked
            .as_ref()
            .map_or(tileink::scene3d::pbr::MAX_MATERIALS, |b| {
                b.view(w.resource::<bevy_tileink::WindowScene>().settings)
                    .material_capacity()
            });
        ensure!(
            count < 100_000 && materials <= capacity,
            "world cell exceeds model capacity"
        );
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
        let last = w
            .query::<&SceneObject>()
            .iter(w)
            .map(|o| o.id)
            .max()
            .unwrap_or(0);
        last.checked_add(snapshot.nodes.len() as u32)
            .context("cell identities exhausted")?;
        let mut entities = HashMap::new();
        let mut actors = vec![];
        let mut members = vec![];
        for (i, n) in snapshot.nodes.iter().enumerate() {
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
            loaded.catalog.restore(&mut e, &n.components);
            if let Some(m) = n.material {
                e.insert(MaterialOverride(m));
            }
            e.insert(ChildOf(n.parent.map_or(anchor, |parent| entities[&parent])));
            let id = e.id();
            entities.insert(n.id, id);
            members.push(id);
            actors.push((n.placement, n.source, id));
        }
        let players = crate::animation::bind_cell(w, &model, &actors);
        w.entity_mut(anchor).insert(CellState::Resident);
        Ok(Self {
            path,
            anchor,
            bytes: super::budget::estimate(&model),
            model: model.into(),
            members,
            players,
        })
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
