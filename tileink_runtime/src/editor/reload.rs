//! A producer decodes a consistent candidate away from the window. Only
//! compatible source layouts can reuse the document's entity and material IDs.
use super::{Factors, Import, Mount, Origin, assets::MountModel};
use crate::{asset::Model, gpu::UploadPlan, studio::Studio};
use anyhow::{Result, ensure};
use std::{path::PathBuf, rc::Rc};
use tileink::scene3d::pbr::EnvironmentMap;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sources {
    pub base: Option<PathBuf>,
    pub imports: Vec<PathBuf>,
    pub panorama: Option<PathBuf>,
}
pub struct Reload {
    sources: Sources,
    geometry: Option<(Model, Vec<Mount>)>,
    panorama: Option<EnvironmentMap>,
}
impl Sources {
    pub fn files(&self) -> impl Iterator<Item = &PathBuf> {
        self.base.iter().chain(&self.imports).chain(&self.panorama)
    }
    pub fn decode(&self, models: bool, sky: bool) -> Result<Reload> {
        let geometry = if models && (self.base.is_some() || !self.imports.is_empty()) {
            let mut model = match &self.base {
                Some(file) => Model::load(file)?,
                None => bevy_tileink::sample(),
            };
            let mut mounts = Vec::new();
            for file in &self.imports {
                mounts.push(model.mount(Import::read(file)?)?);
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
            sources: self.clone(),
            geometry,
            panorama,
        })
    }
}

impl Factors {
    /// Rebase only values which still follow the old file. Saved documents and
    /// undo entries carry the baseline from the time of the edit.
    pub(super) fn rebase(&mut self, old: &Self, new: &Self) {
        for (i, value) in self.color.iter_mut().enumerate() {
            if *value == old.color[i] {
                *value = new.color[i];
            }
        }
        if self.metallic == old.metallic {
            self.metallic = new.metallic;
        }
        if self.roughness == old.roughness {
            self.roughness = new.roughness;
        }
    }
}
impl Studio {
    pub fn sources(&self) -> Sources {
        Sources {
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
            if self
                .history
                .redo
                .iter()
                .any(|entry| entry.detached.is_some())
            {
                ensure!(
                    model.images.len() == self.model.images.len()
                        && model.primitives.len() == self.model.primitives.len(),
                    "changed resource offsets would invalidate redo"
                );
            }
            let available = model
                .primitives
                .iter()
                .map(|p| p.colors.len())
                .max()
                .unwrap_or(0);
            ensure!(self.color_set <= available, "active color set was removed");
            let defaults: Vec<_> = model.materials.iter().map(Factors::from).collect();
            for (i, mat) in model.materials.iter_mut().enumerate() {
                let mut f = Factors::from(&self.model.materials[i]);
                f.rebase(&self.defaults[i], &defaults[i]);
                mat.color = f.color;
                mat.roughness = f.roughness;
                mat.metallic = f.metallic;
            }
            plan = Some(if let Some(gpu) = &mut self.gpu {
                gpu.refresh(&self.model, &model)
                    .map_err(|e| anyhow::anyhow!("{e}"))?
            } else {
                UploadPlan::between(&self.model, &model)
            });
            self.preview = None;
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
