//! A producer decodes a consistent candidate away from the window. Only
//! compatible source layouts can reuse the document's entity and material IDs.
use super::{Factors, Mount, Origin, assets::MountModel};
use crate::{asset::Model, gpu::UploadPlan, studio::Studio};
use anyhow::{Result, ensure};
use std::{path::PathBuf, rc::Rc};
use tileink::scene3d::pbr::EnvironmentMap;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sources {
    pub base: Option<PathBuf>,
    pub imports: Vec<super::Source>,
    pub blank: bool,
    pub dependencies: Vec<PathBuf>,
    pub prefabs: Vec<PathBuf>,
    pub panorama: Option<PathBuf>,
}
pub(crate) type WatchedFiles = std::sync::Arc<std::sync::Mutex<Vec<PathBuf>>>;
pub struct Reload {
    pub(crate) watch: Option<WatchedFiles>,
    sources: Sources,
    geometry: Option<(Model, Vec<Mount>)>,
    panorama: Option<EnvironmentMap>,
}
impl Sources {
    pub(crate) fn models(&self) -> impl Iterator<Item = &PathBuf> {
        let mut paths = Vec::new();
        for part in &self.imports {
            part.file_paths(&mut paths);
        }
        self.base.iter().chain(paths)
    }
    pub fn files(&self) -> impl Iterator<Item = &PathBuf> {
        self.models().chain(&self.panorama).chain(&self.prefabs)
    }
    pub fn decode(&self, models: bool, sky: bool) -> Result<Reload> {
        let geometry = if models && (self.base.is_some() || !self.imports.is_empty()) {
            let mut model = match &self.base {
                Some(file) => crate::asset::SharedModel::load(file)?.into_owned(),
                None if self.blank => super::creation::blank_model(),
                None => bevy_tileink::sample(),
            };
            let mut mounts = Vec::new();
            for file in &self.imports {
                mounts.push(model.mount(file.read()?)?);
            }
            Some((model, mounts))
        } else {
            None
        };
        let panorama = if sky {
            self.panorama
                .as_deref()
                .map(crate::asset::environment)
                .transpose()?
        } else {
            None
        };
        Ok(Reload {
            watch: None,
            sources: self.clone(),
            geometry,
            panorama,
        })
    }
}

impl Factors {
    /// Rebase only values which still follow the old file. Saved documents and
    /// undo entries carry the baseline from the time of the edit.
    pub(super) fn rebase(&mut self, old: &Self, new: &mut Self) {
        // Preserve intent even when an intermediate source happens to match an override.
        new.overrides = old.overrides;
        for (bit, (value, (before, after))) in self
            .channels_mut()
            .zip(old.channels().zip(new.channels()))
            .enumerate()
        {
            if *value != before {
                new.overrides |= 1 << bit;
            }
            if new.overrides & (1 << bit) == 0 {
                *value = after;
            }
        }
    }
    fn channels(&self) -> std::array::IntoIter<f32, 6> {
        [
            self.color[0],
            self.color[1],
            self.color[2],
            self.color[3],
            self.metallic,
            self.roughness,
        ]
        .into_iter()
    }
    fn channels_mut(&mut self) -> impl Iterator<Item = &mut f32> {
        self.color
            .iter_mut()
            .chain([&mut self.metallic, &mut self.roughness])
    }
}
impl Studio {
    pub fn sources(&self) -> Sources {
        Sources {
            dependencies: self.model.dependencies.clone(),
            prefabs: self.prefabs.iter().map(|l| l.file.clone()).collect(),
            blank: matches!(self.source, Origin::Blank),
            base: match &self.source {
                Origin::File(p) => Some(p.clone()),
                _ => None,
            },
            imports: self.imports.iter().map(|m| m.path.clone()).collect(),
            panorama: self.panorama.clone(),
        }
    }
    pub fn apply_reload(&mut self, candidate: Reload) -> Result<Option<UploadPlan>> {
        ensure!(
            self.sources() == candidate.sources,
            "scene references changed during reload"
        );
        let mut plan = None;
        if let Some((mut model, mounts)) = candidate.geometry {
            ensure!(
                !matches!(self.source, Origin::Runtime),
                "runtime-only model has no reload source"
            );
            ensure!(
                model.material_names == self.model.material_names
                    && model.variants == self.model.variants
                    && mounts
                        .iter()
                        .zip(&self.imports)
                        .all(|(a, b)| a.materials == b.materials)
                    && model.nodes.iter().map(|n| (&n.name, n.parent)).eq(self
                        .model
                        .nodes
                        .iter()
                        .map(|n| (&n.name, n.parent))),
                "source layout changed, reopen the model to reimport"
            );
            ensure!(
                crate::animation::compatible(&self.model, &model),
                "animation layout changed, reopen the model to rebind"
            );
            if self
                .history
                .redo
                .iter()
                .any(|entry| !entry.detached.is_empty())
            {
                ensure!(
                    model.images.len() == self.model.images.len()
                        && model.primitives.len() == self.model.primitives.len(),
                    "changed resource offsets would invalidate redo"
                );
            }
            // A retained override can outlive a source mesh, even if only
            // the undo history references it. Validate before GPU publication.
            let keeps_mesh = |source: usize| {
                model
                    .nodes
                    .get(source)
                    .is_none_or(|n| !n.primitives.is_empty())
            };
            ensure!(
                (0..self.scene.len()).all(|i| self.scene.material_override(i).is_none()
                    || keeps_mesh(self.scene.object(i).source))
                    && self
                        .history
                        .undo
                        .iter()
                        .chain(&self.history.redo)
                        .flat_map(|e| &e.state.nodes)
                        .all(|n| n.material.is_none() || keeps_mesh(n.source)),
                "source removed a mesh with an assigned material"
            );
            let available = model
                .primitives
                .iter()
                .map(|p| p.colors.len())
                .max()
                .unwrap_or(0);
            ensure!(self.color_set <= available, "active color set was removed");
            for record in self.history.undo.iter().chain(&self.history.redo) {
                let end = mounts
                    .get(record.mounts)
                    .map_or(model.primitives.len(), |m| m.primitives);
                ensure!(
                    record.mounts > mounts.len()
                        || record.state.color_set == 0
                        || model.primitives[..end]
                            .iter()
                            .any(|p| p.colors.len() >= record.state.color_set),
                    "removed color set is used by undo history"
                );
            }
            let mut defaults: Vec<_> = model.materials.iter().map(Factors::from).collect();
            for (i, mat) in model.materials.iter_mut().enumerate() {
                let mut f = Factors::from(&self.model.materials[i]);
                f.rebase(&self.defaults[i], &mut defaults[i]);
                f.apply(mat);
            }
            plan = Some(if let Some(gpu) = &mut self.gpu {
                gpu.refresh(&self.model, &model)
                    .map_err(|e| anyhow::anyhow!("{e}"))?
            } else {
                UploadPlan::between(&self.model, &model)
            });
            // Publish a new dependency set only when the matching model
            // commits. Failed validation and stale candidates keep the old set.
            if let Some(watch) = candidate.watch {
                *watch.lock().unwrap() = model.dependencies.clone();
            }
            self.model = model.into();
            self.defaults = defaults;
            self.imports = mounts;
            self.bounds_world.clear();
        }
        if let Some(map) = candidate.panorama {
            let current = Rc::new(map);
            for entry in self.history.undo.iter_mut().chain(&mut self.history.redo) {
                if entry.state.panorama == self.panorama {
                    entry.environment = Some(current.clone());
                }
            }
            self.environment_map = Some(current);
        }
        self.reset_history();
        Ok(plan)
    }
}
