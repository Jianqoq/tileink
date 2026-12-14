//! Procedural resources participate in the same mount, undo and serialization
//! rules as files. Only the recipe and editable values go to disk.
use super::{Import, Node, Origin, assets::MountModel, scene};
use crate::{
    asset::{Material, Model},
    studio::Studio,
};
use anyhow::{Result, ensure};
use bevy_reflect::TypePath;
use bevy_tileink::{
    bevy_mesh::Mesh,
    bevy_shape::{Cuboid, Cylinder, Plane3d, Sphere},
    native::Lens,
};
use bevy_transform::components::Transform;
use glam::{Mat4, Vec3};
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, path::PathBuf};

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Empty,
    Cube,
    Sphere,
    Plane,
    Cylinder,
    Camera,
    PointLight,
    Ui,
}
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, Hash)]
#[serde(untagged)]
pub enum Source {
    File(PathBuf),
    Layer {
        layer: u32,
        name: String,
        base: Option<PathBuf>,
        blank: bool,
        parts: Vec<Source>,
    },
    Terrain {
        id: u32,
        terrain: std::sync::Arc<crate::terrain::Terrain>,
    },
    Sample {
        sample: (),
    },
    Builtin {
        primitive: Kind,
    },
}
impl Source {
    pub fn file(&self) -> Option<&PathBuf> {
        match self {
            Self::File(p) => Some(p),
            _ => None,
        }
    }
    pub(crate) fn file_paths<'a>(&'a self, paths: &mut Vec<&'a PathBuf>) {
        if let Self::Layer { base, parts, .. } = self {
            paths.extend(base.as_ref());
            for source in parts {
                source.file_paths(paths);
            }
        } else if let Some(p) = self.file() {
            paths.push(p);
        }
    }
    pub(super) fn map_path(&self, f: impl Fn(&PathBuf) -> Result<PathBuf>) -> Result<Self> {
        self.map_paths(&f)
    }
    fn map_paths(&self, f: &dyn Fn(&PathBuf) -> Result<PathBuf>) -> Result<Self> {
        match self {
            Self::File(p) => Ok(Self::File(f(p)?)),
            Self::Layer {
                layer,
                name,
                base,
                blank,
                parts,
            } => Ok(Self::Layer {
                layer: *layer,
                name: name.clone(),
                base: base.as_ref().map(f).transpose()?,
                blank: *blank,
                parts: parts
                    .iter()
                    .map(|s| s.map_paths(f))
                    .collect::<Result<_>>()?,
            }),
            _ => Ok(self.clone()),
        }
    }
    pub(super) fn read(&self) -> Result<Import> {
        match self {
            Self::File(path) => Import::read(path),
            Self::Layer {
                base,
                name,
                blank,
                parts,
                ..
            } => Ok(Import {
                path: self.clone(),
                model: super::layer::decode(name, base.as_deref(), *blank, parts)?,
            }),
            Self::Terrain { terrain, .. } => Ok(Import {
                path: self.clone(),
                model: terrain.model()?,
            }),
            Self::Sample { .. } => Ok(Import {
                path: self.clone(),
                model: bevy_tileink::sample(),
            }),
            Self::Builtin { primitive } => Ok(Import {
                path: self.clone(),
                model: primitive.model()?,
            }),
        }
    }
}
impl Kind {
    pub const ALL: [Self; 8] = [
        Self::Empty,
        Self::Cube,
        Self::Sphere,
        Self::Plane,
        Self::Cylinder,
        Self::Camera,
        Self::PointLight,
        Self::Ui,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Empty => "Empty",
            Self::Camera => "Camera",
            Self::Cube => "Cube",
            Self::Sphere => "Sphere",
            Self::Plane => "Plane",
            Self::Cylinder => "Cylinder",
            Self::PointLight => "Point light",
            Self::Ui => "UI element",
        }
    }
    pub(super) fn model(self) -> Result<Model> {
        let mut model = Model {
            name: self.label().into(),
            ..Default::default()
        };
        let mesh = match self {
            Self::Cube => Mesh::from(Cuboid::default()),
            Self::Sphere => Mesh::from(Sphere::default()),
            Self::Plane => Mesh::from(Plane3d::default()),
            Self::Cylinder => Mesh::from(Cylinder::default()),
            _ => return Ok(model),
        };
        model
            .primitives
            .push(bevy_tileink::native::primitive(&mesh, 0)?);
        model.materials.push(Material {
            color: [0.62, 0.67, 0.74, 1.],
            metallic: 0.,
            roughness: 0.55,
            double_sided: true,
            ..Default::default()
        });
        model.material_names.push(self.label().into());
        Ok(model)
    }
}
pub(super) fn blank_model() -> Model {
    Model {
        name: "Untitled".into(),
        nodes: vec![crate::asset::Node {
            name: "Scene".into(),
            parent: None,
            local: Mat4::IDENTITY,
            primitives: 0..0,
        }],
        ..Default::default()
    }
}
impl Studio {
    pub fn blank(catalog: super::Components) -> Self {
        let mut s = Self::with_catalog(blank_model(), catalog);
        s.source = Origin::Blank;
        s
    }
    pub fn create(&mut self, kind: Kind, parent: Option<usize>) -> Result<()> {
        ensure!(
            parent.is_none_or(|i| i < self.scene.len()),
            "missing parent"
        );
        let id = self.next_ids(1)?;
        let mut components = super::components::Values::new();
        let mut pose = Transform::default();
        let path = match kind {
            Kind::Ui => Some(bevy_tileink::ui::UiNode::type_path()),
            Kind::Camera => {
                pose = Transform::from_matrix(self.camera.view(Vec3::Y).camera.inverse());
                Some(Lens::type_path())
            }
            Kind::PointLight => {
                pose.translation = Vec3::new(1., 2., 1.);
                Some(super::PointEmitter::type_path())
            }
            _ => None,
        };
        if let Some(path) = path {
            components.insert(path.into(), self.scene.catalog().initial(path)?);
        }
        let old = self.entry();
        let recipe = Source::Builtin { primitive: kind };
        let source = if let Some(m) = self.imports.iter().find(|m| m.path == recipe) {
            m.nodes
        } else {
            let mount = self.model.mount(recipe.read()?)?;
            if let Some(gpu) = &mut self.gpu
                && let Err(e) = gpu.append(&self.model, mount.images)
            {
                self.model.detach(mount);
                anyhow::bail!("{e}")
            }
            self.defaults.extend(
                self.model.materials[mount.materials..]
                    .iter()
                    .map(super::Factors::from),
            );
            let i = mount.nodes;
            self.imports.push(mount);
            i
        };
        // An added root should be immediately visible. Child nodes keep
        // the requested parent's origin as their local pivot.
        let frame_root = parent.is_none() && !self.model.nodes[source].primitives.is_empty();
        if frame_root {
            self.scene.update();
            if let Some(((center, radius), _)) = self.scene_bounds(&self.world(), None) {
                pose.translation = center + Vec3::X * (radius + 0.6);
            }
        }
        let mut nodes = self.scene.snapshot();
        self.selected = nodes.len();
        nodes.push(Node {
            id,
            placement: id,
            material: None,
            source,
            parent: parent.map(|i| nodes[i].id),
            name: kind.label().into(),
            visible: true,
            translation: pose.translation.to_array(),
            rotation: pose.rotation.to_array(),
            scale: pose.scale.to_array(),
            components,
        });
        self.scene.restore(&nodes);
        self.record_structure(old);
        if frame_root {
            self.focus(false);
        }
        Ok(())
    }
    /// Preserve world space and parent-before-child ordering. A sheared local
    /// matrix cannot round-trip through Bevy Transform, so reject it atomically.
    pub fn reparent(&mut self, index: usize, parent: Option<usize>) -> Result<()> {
        ensure!(
            index < self.scene.len() && parent.is_none_or(|p| p < self.scene.len()),
            "missing entity"
        );
        if self.scene.parent(index) == parent {
            return Ok(());
        }
        self.scene.update();
        let mut nodes = self.scene.snapshot();
        let id = nodes[index].id;
        let parent_id = parent.map(|p| nodes[p].id);
        let mut subtree = HashSet::from([id]);
        let mut moving = vec![];
        nodes.retain(|n| {
            if n.id == id || n.parent.is_some_and(|p| subtree.contains(&p)) {
                subtree.insert(n.id);
                moving.push(n.clone());
                false
            } else {
                true
            }
        });
        ensure!(
            parent_id.is_none_or(|p| !subtree.contains(&p)),
            "cannot parent an entity to its own subtree"
        );
        let local = parent.map_or(Mat4::IDENTITY, |i| self.scene.global(i).inverse())
            * self.scene.global(index);
        ensure!(local.is_finite(), "singular parent");
        let pose = Transform::from_matrix(local);
        ensure!(
            pose.to_matrix().abs_diff_eq(local, 0.0001),
            "reparenting would shear the transform"
        );
        let root = &mut moving[0];
        root.parent = parent_id;
        root.translation = pose.translation.to_array();
        root.rotation = pose.rotation.to_array();
        root.scale = pose.scale.to_array();
        let at = parent_id.map_or(nodes.len(), |p| {
            nodes.iter().position(|n| n.id == p).unwrap() + 1
        });
        nodes.splice(at..at, moving);
        scene::validate(&nodes, &self.model)?;
        let old = self.entry();
        self.scene.restore(&nodes);
        self.selected = at;
        self.record_structure(old);
        Ok(())
    }
}
