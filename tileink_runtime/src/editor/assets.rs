//! A document has one atlas and material table. Rebase every source-local
//! reference once when mounting a file. Repeated placements share those entries.
use super::{Origin, SceneObject, Source};
use crate::{
    asset::{Model, Node},
    studio::Studio,
};
use anyhow::{Context, Result, ensure};
use bevy_transform::components::Transform;
use glam::{Mat4, Vec3};
use std::{ops::Range, path::Path};

pub struct Import {
    pub(super) path: Source,
    pub(super) model: Model,
}
impl Import {
    pub fn read(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref().canonicalize()?;
        let model = crate::asset::SharedModel::load(&path)?.into_owned();
        Ok(Self {
            path: Source::File(path),
            model,
        })
    }
}
/// The starting indices also delimit the suffix to move to the redo stack.
/// No decoded texture data is cloned when undoing an import.
pub(crate) struct Mount {
    pub(super) path: Source,
    name: String,
    pub(super) nodes: usize,
    pub(super) primitives: usize,
    pub(super) materials: usize,
    pub(super) images: usize,
    dependencies: usize,
    variants: usize,
    warnings: usize,
    rigs: usize,
}
pub(super) struct Detached {
    mount: Mount,
    data: Model,
    defaults: Vec<super::Factors>,
}
pub(super) trait MountModel {
    fn mount(&mut self, import: Import) -> Result<Mount>;
    fn append(&mut self, part: Model);
    fn detach(&mut self, mount: Mount) -> Detached;
}
impl MountModel for Model {
    fn mount(&mut self, import: Import) -> Result<Mount> {
        let Import {
            path,
            model: mut part,
        } = import;
        ensure!(
            self.materials.len() + part.materials.len() <= tileink::scene3d::pbr::MAX_MATERIALS,
            "scene material table is full"
        );
        ensure!(
            self.nodes.len() + part.nodes.len() < 100_000,
            "too many source nodes"
        );
        let mount = Mount {
            path,
            name: part.name.clone(),
            nodes: self.nodes.len(),
            primitives: self.primitives.len(),
            materials: self.materials.len(),
            images: self.images.len(),
            dependencies: self.dependencies.len(),
            variants: self.variants.len(),
            warnings: self.warnings.len(),
            rigs: self.rigs.len(),
        };
        for rig in &mut part.rigs {
            rig.offset += mount.nodes + 1;
        }
        for mat in &mut part.materials {
            for map in mat.maps.iter_mut().flatten() {
                map.image += mount.images;
            }
        }
        for p in &mut part.primitives {
            p.material += mount.materials;
            for (variant, material) in &mut p.variants {
                *variant += mount.variants;
                *material += mount.materials;
            }
        }
        for node in &mut part.nodes {
            node.parent = Some(node.parent.map_or(mount.nodes, |i| i + mount.nodes + 1));
            node.primitives =
                node.primitives.start + mount.primitives..node.primitives.end + mount.primitives;
        }
        // Give multi-root files a single handle for placement and deletion.
        self.nodes.push(Node {
            name: part.name.clone(),
            parent: None,
            local: Mat4::IDENTITY,
            primitives: if matches!(mount.path, Source::Builtin { .. } | Source::Terrain { .. }) {
                mount.primitives..mount.primitives + part.primitives.len()
            } else {
                0..0
            },
        });
        self.append(part);
        Ok(mount)
    }
    fn append(&mut self, part: Model) {
        self.nodes.extend(part.nodes);
        self.primitives.extend(part.primitives);
        self.materials.extend(part.materials);
        self.images.extend(part.images);
        self.material_names.extend(part.material_names);
        self.dependencies.extend(part.dependencies);
        self.variants.extend(part.variants);
        self.warnings.extend(part.warnings);
        self.rigs.extend(part.rigs);
    }
    fn detach(&mut self, mount: Mount) -> Detached {
        let data = Model {
            name: mount.name.clone(),
            nodes: self.nodes.split_off(mount.nodes),
            primitives: self.primitives.split_off(mount.primitives),
            materials: self.materials.split_off(mount.materials),
            material_names: self.material_names.split_off(mount.materials),
            images: self.images.split_off(mount.images),
            dependencies: self.dependencies.split_off(mount.dependencies),
            variants: self.variants.split_off(mount.variants),
            warnings: self.warnings.split_off(mount.warnings),
            rigs: self.rigs.split_off(mount.rigs),
        };
        Detached {
            data,
            mount,
            defaults: Vec::new(),
        }
    }
}
impl Studio {
    pub fn asset_count(&self) -> usize {
        self.imports.len() + 1
    }
    pub fn asset_name(&self, id: usize) -> &str {
        if id == 0 {
            &self.model.name
        } else {
            &self.imports[id - 1].name
        }
    }
    pub fn entity_asset(&self, i: usize) -> usize {
        let source = self.scene.object(i).source;
        self.imports.partition_point(|mount| mount.nodes <= source)
    }
    pub fn asset_materials(&self, id: usize) -> Range<usize> {
        let first = if id == 0 {
            0
        } else {
            self.imports[id - 1].materials
        };
        first
            ..self
                .imports
                .get(id)
                .map_or(self.model.materials.len(), |m| m.materials)
    }
    pub fn asset_nodes(&self, id: usize) -> Range<usize> {
        let start = if id == 0 {
            0
        } else {
            self.imports[id - 1].nodes
        };
        start
            ..self
                .imports
                .get(id)
                .map_or(self.model.nodes.len(), |next| next.nodes)
    }
    pub fn asset_stats(&self, id: usize) -> (usize, usize) {
        let mut triangles = 0;
        let mut count = 0;
        let range = self.asset_nodes(id);
        for n in &self.model.nodes[range.clone()] {
            for p in &self.model.primitives[n.primitives.clone()] {
                triangles += p.indices.len() / 3;
            }
        }
        for i in 0..self.scene.len() {
            let src = self.scene.object(i).source;
            if range.contains(&src) && self.scene.parent(i).is_none() {
                count += 1;
            }
        }
        (count, triangles)
    }
    pub fn import(&mut self, import: Import) -> Result<()> {
        if matches!(&self.source,Origin::File(path) if Some(path)==import.path.file()) {
            return self.place_asset(0);
        }
        if let Some(i) = self.imports.iter().position(|m| m.path == import.path) {
            return self.place_asset(i + 1);
        }
        let old = self.entry();
        let mount = self.model.mount(import)?;
        let sources = mount.nodes..self.model.nodes.len();
        let staged = (|| -> Result<_> {
            let ids = self.next_ids(sources.len())?;
            if let Some(gpu) = &mut self.gpu {
                gpu.append(&self.model, mount.images)
                    .map_err(|e| anyhow::anyhow!("{e}"))?;
            }
            Ok(ids)
        })();
        let ids = match staged {
            Ok(ids) => ids,
            Err(error) => {
                self.model.detach(mount);
                return Err(error);
            }
        };
        self.defaults.extend(
            self.model.materials[mount.materials..]
                .iter()
                .map(super::Factors::from),
        );
        self.imports.push(mount);
        self.place(sources, ids);
        self.record_structure(old);
        self.focus(false);
        Ok(())
    }
    pub fn place_asset(&mut self, id: usize) -> Result<()> {
        ensure!(id < self.asset_count(), "missing asset");
        if id > 0
            && let Source::Builtin { primitive } = self.imports[id - 1].path
        {
            return self.create(primitive, None);
        }
        // Layer recipes store source geometry only. The editable subtree
        // also owns the components, parenting and material overrides.
        if id > 0 && matches!(self.imports[id - 1].path, Source::Layer { .. }) {
            let root = (0..self.scene.len())
                .find(|&i| self.scene.object(i).source == self.imports[id - 1].nodes)
                .context("layer was removed, import its scene again")?;
            self.batch(&[root], super::Batch::Duplicate)?;
            self.focus(false);
            return Ok(());
        }
        let sources = self.asset_nodes(id);
        let first = self.next_ids(sources.len())?;
        let old = self.entry();
        self.place(sources, first);
        self.record_structure(old);
        self.focus(false);
        Ok(())
    }
    pub(super) fn next_ids(&self, count: usize) -> Result<u32> {
        ensure!(
            count > 0 && self.scene.len() + count <= 100_000,
            "scene entity limit reached"
        );
        let last = self.scene.last_identity();
        last.checked_add(count as u32)
            .context("scene IDs exhausted")?;
        Ok(last + 1)
    }
    fn place(&mut self, range: Range<usize>, first: u32) {
        let start = self.scene.len();
        let base = range.start;
        // Preserve model units and all relative transforms. Position the new
        // group beside the current scene with their ground planes aligned.
        let mut min = Vec3::splat(f32::INFINITY);
        let mut max = -min;
        let mut world = Vec::<Mat4>::with_capacity(range.len());
        for i in range.clone() {
            let node = &self.model.nodes[i];
            let matrix = node
                .parent
                .map_or(node.local, |p| world[p - base] * node.local);
            world.push(matrix);
            for p in &self.model.primitives[node.primitives.clone()] {
                for &j in &p.indices {
                    let v = matrix.transform_point3(p.vertices[j as usize].position.into());
                    min = min.min(v);
                    max = max.max(v);
                }
            }
        }
        self.scene.update();
        self.update_bounds(&self.world());
        let offset = if !min.is_finite() {
            Vec3::ZERO
        } else {
            Vec3::new(
                self.bounds.0.x + self.bounds.1 * 1.05 - min.x,
                self.grid_floor() - min.y,
                self.bounds.0.z - (min.z + max.z) * 0.5,
            )
        };
        for (k, source) in range.enumerate() {
            let n = &self.model.nodes[source];
            let mut pose = Transform::from_matrix(n.local);
            if n.parent.is_none() {
                pose.translation += offset;
            }
            self.scene.spawn(
                SceneObject {
                    id: first + k as u32,
                    source,
                    visible: true,
                },
                first,
                &n.name,
                pose,
                n.parent.map(|p| start + (p - base)),
            );
        }
        self.selected = start;
    }
    pub(super) fn detach_last(&mut self) -> Detached {
        self.gpu = None;
        self.preview = None;
        let mount = self.imports.pop().expect("last import");
        let defaults = self.defaults.split_off(mount.materials);
        let mut detached = self.model.detach(mount);
        detached.defaults = defaults;
        detached
    }
    pub(super) fn reattach(&mut self, mut asset: Detached) {
        self.gpu = None;
        self.preview = None;
        self.defaults.extend(asset.defaults);
        // A reload may inline a buffer or replace diagnostics while the
        // import is on the redo stack. These lists have no stable indices.
        asset.mount.dependencies = self.model.dependencies.len();
        asset.mount.warnings = self.model.warnings.len();
        self.model.append(asset.data);
        self.imports.push(asset.mount);
    }
}
