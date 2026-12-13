//! Cell-local indices remain stable in the saved scene. When an earlier
//! cell leaves, only rebased draw indices change for surviving entities.
use super::{CellMember, CellState, Entity, PathBuf, PreparedLayer, World, WorldCell};
use crate::asset::Model;
use crate::editor::{Import, Source, assets::MountModel};
use anyhow::{Context, Result, ensure};
use bevy_ecs::prelude::{ChildOf, Name};
use bevy_reflect::TypePath;
use bevy_tileink::{MaterialOverride, SceneObject};
use std::collections::HashMap;
pub(super) struct Resident {
    pub path: PathBuf,
    anchor: Entity,
    model: Model,
    members: Vec<(Entity, usize)>,
    players: Vec<Entity>,
    offset: usize,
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
        ensure!(
            count < 100_000 && materials <= tileink::scene3d::pbr::MAX_MATERIALS,
            "world cell exceeds model capacity"
        );
        ensure!(
            snapshot
                .nodes
                .iter()
                .all(|n| !n.components.contains_key(WorldCell::type_path())),
            "a streamed cell cannot contain more cell anchors"
        );
        for (i, (mat, mut f)) in model
            .materials
            .iter_mut()
            .zip(snapshot.materials)
            .enumerate()
        {
            if let Some(prior) = snapshot.defaults.get(i) {
                f.rebase(prior, &mut super::super::Factors::from(&*mat));
            }
            f.apply(mat);
        }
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
            members.push((id, n.source));
            actors.push((n.placement, n.source, id));
        }
        let players = crate::animation::bind_cell(w, &model, &actors);
        w.entity_mut(anchor).insert(CellState::Resident);
        Ok(Self {
            path,
            anchor,
            model,
            members,
            players,
            offset: 0,
        })
    }
    pub(super) fn append(&mut self, w: &mut World, model: &mut Model) -> Result<()> {
        let mount = model.mount(Import {
            path: Source::File(self.path.clone()),
            model: self.model.clone(),
        })?;
        for &(entity, source) in &self.members {
            if let Some(mut o) = w.get_mut::<SceneObject>(entity) {
                o.source = mount.nodes + 1 + source;
            }
            if let Some(mut slot) = w.get_mut::<MaterialOverride>(entity)
                && (self.offset..self.offset + self.model.materials.len()).contains(&slot.0)
            {
                slot.0 = mount.materials + (slot.0 - self.offset);
            }
        }
        self.offset = mount.materials;
        Ok(())
    }
    pub(super) fn release(&self, w: &mut World) {
        for &e in &self.players {
            let _ = w.try_despawn(e);
        }
        for &(id, _) in self.members.iter().rev() {
            let _ = w.try_despawn(id);
        }
        if let Ok(mut e) = w.get_entity_mut(self.anchor) {
            e.remove::<CellState>();
        }
    }
}
