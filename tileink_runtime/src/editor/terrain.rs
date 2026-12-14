//! Terrain is a shared procedural asset. Undo keeps the previous immutable
//! recipe, never a copy of the rest of the scene or a live device object.
use super::{Import, Source};
use crate::{
    studio::Studio,
    terrain::{Brush, Terrain},
};
use anyhow::{Context, Result, ensure};
use glam::Vec2;
use std::sync::Arc;
pub(super) type Terrains = Vec<(usize, Arc<Terrain>)>;

impl Studio {
    pub fn add_terrain(&mut self, terrain: Terrain) -> Result<()> {
        let id = self.next_ids(1)?;
        let model = terrain.model()?;
        self.import(Import {
            path: Source::Terrain {
                terrain: Arc::new(terrain),
                id,
            },
            model,
        })?;
        self.settings.lod = self.settings.lod.max(1.);
        Ok(())
    }
    pub fn terrain(&self, index: usize) -> Option<&Terrain> {
        if index >= self.scene.len() {
            return None;
        }
        let m = self.imports.get(self.entity_asset(index).checked_sub(1)?)?;
        match &m.path {
            Source::Terrain { terrain, .. } => Some(terrain),
            _ => None,
        }
    }
    pub(super) fn terrain_history(&self) -> Terrains {
        self.imports
            .iter()
            .enumerate()
            .filter_map(|(i, m)| match &m.path {
                Source::Terrain { terrain, .. } => Some((i, terrain.clone())),
                _ => None,
            })
            .collect()
    }
    pub(super) fn restore_terrain(&mut self, i: usize, recipe: Arc<Terrain>) {
        let m = &mut self.imports[i];
        let Source::Terrain { terrain, .. } = &mut m.path else {
            return;
        };
        if Arc::ptr_eq(terrain, &recipe) {
            return;
        }
        let mut data = recipe.build();
        for p in &mut data.primitives {
            p.material += m.materials;
        }
        let mut next = self.model.clone();
        for (k, patch) in data.primitives.into_iter().enumerate() {
            next.primitives[m.primitives + k] = patch;
        }
        for (k, img) in data.images.into_iter().enumerate() {
            next.images[m.images + k] = img;
        }
        // A failed optional incremental refresh falls back to a clean upload.
        if let Some(gpu) = &mut self.gpu
            && gpu.refresh(&self.model, &next).is_err()
        {
            self.gpu = None;
        }
        self.preview = None;
        self.model = next;
        *terrain = recipe;
        self.bounds_world.clear();
        self.reset_history();
    }
    pub fn edit_terrain(&mut self, apply: impl FnOnce(&mut Terrain) -> Result<()>) -> Result<()> {
        let mut next = self
            .terrain(self.selected)
            .context("select a terrain asset")?
            .clone();
        apply(&mut next)?;
        next.validate()?;
        let current = self.terrain(self.selected).unwrap();
        ensure!(
            next.side() == current.side(),
            "cannot change patch count in a stroke"
        );
        if *current == next {
            return Ok(());
        }
        let i = self.entity_asset(self.selected) - 1;
        let old = self.entry();
        self.restore_terrain(i, Arc::new(next));
        self.record_structure(old);
        Ok(())
    }
    pub fn paint_terrain(
        &mut self,
        points: &[Vec2],
        brush: Brush,
        radius: f32,
        strength: f32,
    ) -> Result<()> {
        ensure!(!points.is_empty() && points.len() <= 4096, "invalid stroke");
        self.edit_terrain(|t| {
            for &at in points {
                t.dab(at, brush, radius, strength)?;
            }
            Ok(())
        })
    }
    pub fn terrain_hit(&mut self, uv: Vec2) -> Option<Vec2> {
        self.terrain(self.selected)?;
        let (i, p) = self.pick_local(uv)?;
        (i == self.selected).then_some(Vec2::new(p.x, p.z))
    }
}

#[test]
fn terrain_storage_and_history_are_placement_safe() -> Result<()> {
    let mut s = Studio::default();
    s.add_terrain(Terrain::new(32, 24, 7)?)?;
    let i = s.selected;
    let count = s.model.primitives.len();
    s.paint_terrain(&[Vec2::ZERO], Brush::Raise, 3., 1.)?;
    s.paint_terrain(&[Vec2::ZERO], Brush::Stone, 5., 1.)?;
    assert!(s.undo() && s.undo());
    assert_eq!(s.terrain(i).unwrap().elevation(Vec2::ZERO), Some(0.));
    assert!(s.redo() && s.redo());
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("hill.tkscene");
    s.save_scene(&path)?;
    let loaded = super::Loaded::open(path)?.activate();
    assert_eq!(loaded.model.primitives.len(), count);
    assert_eq!(loaded.terrain(i), s.terrain(i));
    assert_eq!(loaded.model.images, s.model.images);
    assert!(
        s.edit_terrain(|t| {
            *t = Terrain::new(64, 12, 5)?;
            Ok(())
        })
        .is_err()
    );
    assert_eq!(s.terrain(i).unwrap().elevation(Vec2::ZERO), Some(1.));
    Ok(())
}
