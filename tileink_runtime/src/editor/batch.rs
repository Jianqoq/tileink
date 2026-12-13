//! Selection batches operate on a single scene snapshot. Parent and child
//! selections are a union of subtrees, so each node is cloned or removed once.
use super::Scene;
use crate::studio::Studio;
use anyhow::{Result, ensure};
use glam::Vec3;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug)]
pub enum Batch {
    Duplicate,
    Delete,
    Visible(bool),
    Material(Option<usize>),
}

impl Scene {
    fn selected_ids(&self, set: &[usize]) -> Result<HashSet<u32>> {
        ensure!(
            !set.is_empty() && set.iter().all(|&i| i < self.len()),
            "invalid selection"
        );
        Ok(set.iter().map(|&i| self.object(i).id).collect())
    }
    pub fn duplicate(&mut self, index: usize, offset: Vec3) -> Result<usize> {
        Ok(self.copy_group(&[index], offset)?[0])
    }
    fn copy_group(&mut self, set: &[usize], offset: Vec3) -> Result<Vec<usize>> {
        let roots = self.selected_ids(set)?;
        let mut nodes = self.snapshot();
        let mut next = self.last_identity();
        let mut remap = HashMap::new();
        let mut groups = HashMap::new();
        let mut copies = Vec::new();
        for i in 0..nodes.len() {
            let parent = nodes[i].parent.and_then(|p| remap.get(&p).copied());
            if parent.is_none() && !roots.contains(&nodes[i].id) {
                continue;
            }
            let mut n = nodes[i].clone();
            if let Some(id) = parent {
                n.parent = Some(id);
            } else {
                n.translation = (Vec3::from(n.translation) + offset).to_array();
                n.name.push_str(" copy");
            }
            ensure!(
                nodes.len() < 100_000 && n.name.len() <= 1024,
                "entity limit reached"
            );
            next = next
                .checked_add(1)
                .ok_or_else(|| anyhow::anyhow!("scene IDs exhausted"))?;
            remap.insert(n.id, next);
            if roots.contains(&n.id) {
                copies.push(nodes.len());
            }
            n.id = next;
            n.placement = *groups.entry(n.placement).or_insert(next);
            nodes.push(n);
        }
        self.restore(&nodes);
        Ok(copies)
    }
    pub fn remove(&mut self, index: usize) -> Result<usize> {
        self.remove_group(&[index])
    }
    fn remove_group(&mut self, set: &[usize]) -> Result<usize> {
        let mut removed = self.selected_ids(set)?;
        let mut nodes = self.snapshot();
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
        Ok(set[0].min(nodes.len() - 1))
    }
    pub fn material_override(&self, index: usize) -> Option<usize> {
        self.world()
            .get::<bevy_tileink::MaterialOverride>(self.entity(index))
            .map(|m| m.0)
    }
}

impl Studio {
    pub fn search_entities(&self, text: &str) -> Vec<usize> {
        let q = text.trim().to_lowercase();
        (0..self.scene.len())
            .filter(|&i| {
                q.is_empty()
                    || self.scene.name(i).to_lowercase().contains(&q)
                    || q.strip_prefix('#').and_then(|v| v.parse::<u32>().ok())
                        == Some(self.scene.object(i).id)
            })
            .collect()
    }
    pub fn batch(&mut self, set: &[usize], action: Batch) -> Result<Vec<usize>> {
        self.scene.selected_ids(set)?;
        let old = self.entry();
        let result = match action {
            Batch::Duplicate => self.scene.copy_group(set, Vec3::X * self.bounds.1 * 0.35)?,
            Batch::Delete => {
                let id = self.scene.remove_group(set)?;
                self.unlink_missing();
                vec![id]
            }
            Batch::Visible(show) => {
                for &i in set {
                    if self.scene.object(i).visible != show {
                        self.scene.toggle(i);
                    }
                }
                set.to_vec()
            }
            Batch::Material(next) => {
                ensure!(
                    next.is_none_or(|m| m < self.model.materials.len()),
                    "unknown material"
                );
                ensure!(
                    set.iter()
                        .all(|&i| !self.model.nodes[self.scene.object(i).source]
                            .primitives
                            .is_empty()),
                    "select only mesh entities"
                );
                for &i in set {
                    let entity = self.scene.entity(i);
                    let mut item = self.scene.app.world_mut().entity_mut(entity);
                    if let Some(m) = next {
                        item.insert(bevy_tileink::MaterialOverride(m));
                    } else {
                        item.remove::<bevy_tileink::MaterialOverride>();
                    }
                }
                self.scene.extraction_dirty = true;
                set.to_vec()
            }
        };
        self.selected = result[0];
        self.record_structure(old);
        Ok(result)
    }
}
