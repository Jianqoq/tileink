//! CPU-only static scene import. GPU allocations happen on the window's device
//! only after the entire model validates, so a failed reload keeps the old scene.
pub mod animation;
mod cache;
pub use cache::ModelCache;
mod compression;
mod lods;
pub use lods::FilteredLevel;
pub(crate) mod texture;
pub use texture::MaterialImage;
mod exchange;
mod io;
pub use io::environment;
mod materials;
pub(crate) mod mesh;
mod tangents;
use anyhow::{Context, Result, ensure};
use glam::{Mat4, Vec3};
use std::{ops::Range, path::Path};
use tileink::scene3d::Vertex;
pub use tileink::scene3d::pbr::{Attributes, Material};

/// Studio and game worlds share immutable decoded assets until the first
/// edit. A running game cannot modify the authoring copy through its handle.
#[derive(Clone, bevy_asset::Asset, bevy_reflect::TypePath)]
pub struct SharedModel(std::sync::Arc<Model>);
impl From<Model> for SharedModel {
    fn from(model: Model) -> Self {
        Self(std::sync::Arc::new(model))
    }
}
impl std::ops::Deref for SharedModel {
    type Target = Model;
    fn deref(&self) -> &Model {
        &self.0
    }
}
impl std::ops::DerefMut for SharedModel {
    fn deref_mut(&mut self) -> &mut Model {
        std::sync::Arc::make_mut(&mut self.0)
    }
}

#[derive(Clone, Default)]
pub struct Model {
    pub name: String,
    pub nodes: Vec<Node>,
    pub primitives: Vec<Primitive>,
    pub materials: Vec<Material>,
    pub material_names: Vec<String>,
    pub variants: Vec<String>,
    pub images: Vec<MaterialImage>,
    /// Exact sidecars read by the model loader, including resolved link targets.
    pub dependencies: Vec<std::path::PathBuf>,
    pub warnings: Vec<String>,
    pub rigs: Vec<animation::Rig>,
}
#[derive(Clone)]
pub struct Primitive {
    /// Pre-filtered rigid replacements, in ascending mesh-space error.
    pub lods: Vec<FilteredLevel>,
    pub bind: Option<std::sync::Arc<bevy_mesh::Mesh>>,
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    pub material: usize,
    pub attributes: Vec<Attributes>,
    /// COLOR_0 stays in the default vertex stream. Higher sets are opt-in.
    pub colors: Vec<Vec<[f32; 4]>>,
    pub variants: Vec<(usize, usize)>,
}
impl Primitive {
    pub fn selected(&self, variant: Option<usize>) -> usize {
        variant
            .and_then(|id| self.variants.iter().find(|m| m.0 == id))
            .map_or(self.material, |m| m.1)
    }
}
#[derive(Clone)]
pub struct Node {
    pub name: String,
    pub parent: Option<usize>,
    pub local: Mat4,
    pub primitives: Range<usize>,
}

impl Model {
    pub fn load(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref().canonicalize()?;
        let root = path.parent().context("missing model directory")?;
        let name = path
            .file_name()
            .context("missing model name")?
            .to_string_lossy()
            .into_owned();
        Self::decode(name, &io::read(&path)?, root)
    }
    pub fn decode(name: String, bytes: &[u8], root: &Path) -> Result<Self> {
        Self::decode_files(name, bytes, &cache::Files::new(root, false))
    }
    fn decode_files(name: String, bytes: &[u8], root: &cache::Files<'_>) -> Result<Self> {
        match Path::new(&name).extension().and_then(|e| e.to_str()) {
            Some(e) if e.eq_ignore_ascii_case("obj") => return exchange::obj(name, bytes, root),
            Some(e) if e.eq_ignore_ascii_case("stl") => return exchange::stl(name, bytes),
            Some(e) if e.eq_ignore_ascii_case("fbx") => {
                anyhow::bail!("FBX is not supported. Export as GLB first.")
            }
            _ => {}
        }
        let (g, json, buffers) = materials::document(bytes, root)?;
        let scene = g
            .default_scene()
            .or_else(|| g.scenes().next())
            .context("no glTF scene")?;
        let images = g
            .images()
            .map(|img| match img.source() {
                gltf::image::Source::View { view, .. } => MaterialImage::decode(
                    &buffers[view.buffer().index()][view.offset()..view.offset() + view.length()],
                ),
                gltf::image::Source::Uri { uri, .. } => MaterialImage::decode(&io::uri(root, uri)?),
            })
            .collect::<Result<Vec<_>>>()?;
        let warnings = Vec::new();
        let mut source_indices = std::collections::HashMap::new();
        let variants = materials::variants(&json)?;
        let mut materials = Vec::new();
        let mut material_names = Vec::new();
        let textures = g.textures().collect::<Vec<_>>();
        for m in g.materials() {
            material_names.push(
                m.name()
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("Material {}", m.index().unwrap_or_default() + 1)),
            );
            materials.push(materials::read(
                &json["materials"][materials.len()],
                &textures,
            )?);
        }
        let fallback = materials.len();
        let capacity = tileink::scene3d::pbr::MAX_MATERIALS;
        ensure!(
            fallback <= capacity,
            "material table exceeds {capacity} rows"
        );
        let mut seen = vec![false; g.nodes().len()];
        let mut stack = scene.nodes().map(|n| (None, n)).collect::<Vec<_>>();
        stack.reverse();
        let mut ranges = vec![None; g.meshes().len()];
        let mut primitives = Vec::new();
        let mut nodes = Vec::new();
        while let Some((parent, node)) = stack.pop() {
            ensure!(
                !std::mem::replace(&mut seen[node.index()], true),
                "cycle or duplicate node in scene"
            );
            source_indices.insert(node.index(), nodes.len());
            let local = Mat4::from_cols_array_2d(&node.transform().matrix());
            ensure!(
                local.is_finite() && local.determinant() != 0.0,
                "invalid transform"
            );
            let range = if let Some(mesh) = node.mesh() {
                if ranges[mesh.index()].is_none() {
                    let first = primitives.len();
                    for p in mesh.primitives() {
                        // The default row belongs to the active scene only when
                        // a primitive actually refers to the implicit material.
                        if p.material().index().is_none() && materials.len() == fallback {
                            ensure!(
                                fallback < capacity,
                                "default material would exceed {capacity} rows"
                            );
                            materials.push(Material::default());
                            material_names.push("Default".to_owned());
                        }
                        let raw = &json["meshes"][mesh.index()]["primitives"][p.index()];
                        let mappings = materials::mappings(raw, variants.len(), fallback)?;
                        let mut base = mesh::read(p, &buffers, &materials, mappings)?;
                        lods::read(
                            &mut base,
                            &raw["extras"]["tileinkLods"],
                            &g,
                            &buffers,
                            &materials,
                        )?;
                        primitives.push(base);
                    }
                    ranges[mesh.index()] = Some(first..primitives.len());
                }
                ranges[mesh.index()].clone().context("mesh not loaded")?
            } else {
                0..0
            };
            let id = nodes.len();
            let label = node
                .name()
                .or_else(|| node.mesh().and_then(|m| m.name()))
                .map(str::to_owned)
                .unwrap_or_else(|| format!("Node {}", node.index() + 1));
            nodes.push(Node {
                name: label,
                parent,
                local,
                primitives: range,
            });
            let start = stack.len();
            stack.extend(node.children().map(|n| (Some(id), n)));
            stack[start..].reverse();
        }
        ensure!(!primitives.is_empty(), "scene has no geometry");
        let rigs = animation::read(&g, &buffers, &source_indices, &nodes, &primitives)?;
        let model = Self {
            name,
            nodes,
            primitives,
            materials,
            material_names,
            variants,
            images,
            warnings,
            dependencies: vec![],
            rigs,
        };
        ensure!(
            model.bounds(&model.world(&[]), None).is_some(),
            "model has no finite spatial extent"
        );
        Ok(model)
    }
    pub fn world(&self, edits: &[Mat4]) -> Vec<Mat4> {
        let mut world = Vec::with_capacity(self.nodes.len());
        for (i, n) in self.nodes.iter().enumerate() {
            let parent = n.parent.map_or(Mat4::IDENTITY, |p| world[p]);
            world.push(parent * n.local * edits.get(i).copied().unwrap_or(Mat4::IDENTITY));
        }
        world
    }
    pub fn bounds(&self, world: &[Mat4], selected: Option<usize>) -> Option<(Vec3, f32)> {
        let mut min = Vec3::splat(f32::INFINITY);
        let mut max = -min;
        let mut include = vec![false; self.nodes.len()];
        for (i, n) in self.nodes.iter().enumerate() {
            include[i] =
                selected.is_none() || selected == Some(i) || n.parent.is_some_and(|p| include[p]);
            if !include[i] {
                continue;
            }
            for p in &self.primitives[n.primitives.clone()] {
                for &v in &p.indices {
                    let point =
                        world[i].transform_point3(Vec3::from(p.vertices[v as usize].position));
                    min = min.min(point);
                    max = max.max(point);
                }
            }
        }
        let radius = (max - min).length() * 0.5;
        (radius.is_finite() && radius > 0.).then_some(((min + max) * 0.5, radius))
    }
}
