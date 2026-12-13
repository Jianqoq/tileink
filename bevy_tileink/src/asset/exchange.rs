//! Geometry exchange formats use the same validated scene representation as
//! glTF. Keep OBJ's per-corner seams and STL's flat facets when indexing.
use super::{Material, Model, Node, io, mesh};
use anyhow::{Context, Result, ensure};
use glam::{Mat4, Vec3};
use std::{io::Cursor, path::Path};
use tileink::scene3d::Vertex;
use tileink::scene3d::{
    AddressMode,
    pbr::{Map, Slot},
};

fn matte() -> Material {
    Material {
        double_sided: true,
        metallic: 0.,
        roughness: 0.56,
        color: [0.52, 0.56, 0.60, 1.],
        ..Material::default()
    }
}
fn node(name: String, i: usize) -> Node {
    Node {
        name,
        parent: None,
        local: Mat4::IDENTITY,
        primitives: i..i + 1,
    }
}

pub fn stl(name: String, bytes: &[u8]) -> Result<Model> {
    let mut input = Cursor::new(bytes);
    let triangles = stl_io::create_stl_reader(&mut input)?;
    let mut vertices = Vec::new();
    for face in triangles {
        let face = face?;
        let points = face.vertices.map(|v| Vec3::new(v[0], v[1], v[2]));
        ensure!(
            points.iter().all(|p| p.is_finite()),
            "non-finite STL vertex"
        );
        let [a, b, c] = points;
        // Exporters commonly write zero normals. Winding is authoritative.
        let Some(normal) = (b - a).cross(c - a).try_normalize() else {
            continue;
        };
        vertices.extend(points.map(|p| Vertex {
            position: p.to_array(),
            normal: normal.to_array(),
            uv: [0.; 2],
        }));
    }
    ensure!(!vertices.is_empty(), "STL contains no valid facets");
    let indices = (0..vertices.len() as u32).collect();
    Ok(Model {
        nodes: vec![node(name.clone(), 0)],
        name,
        primitives: vec![super::Primitive {
            bind: None,
            attributes: vec![super::Attributes::default(); vertices.len()],
            variants: vec![],
            colors: vec![],
            vertices,
            indices,
            material: 0,
        }],
        materials: vec![matte()],
        material_names: vec!["Default".into()],
        variants: vec![],
        images: Vec::new(),
        warnings: vec![],
        rigs: vec![],
    })
}

fn local(dir: &Path, child: &Path) -> Result<std::path::PathBuf> {
    ensure!(
        child.is_relative() && !child.to_string_lossy().contains(':'),
        "expected relative resource path"
    );
    let path = dir.join(child).canonicalize()?;
    ensure!(path.starts_with(dir), "resource outside model directory");
    Ok(path)
}

pub fn obj(name: String, bytes: &[u8], root: &Path) -> Result<Model> {
    let options = tobj::LoadOptions {
        single_index: true,
        triangulate: true,
        ignore_points: true,
        ignore_lines: true,
    };
    let root = root.canonicalize()?;
    let (parts, library) = tobj::load_obj_buf(&mut Cursor::new(bytes), &options, |filename| {
        let path = local(&root, filename).map_err(|_| tobj::LoadError::OpenFileFailed)?;
        let bytes = io::read(&path).map_err(|_| tobj::LoadError::ReadError)?;
        let (mut materials, lookup) = tobj::load_mtl_buf(&mut Cursor::new(bytes))?;
        // Resolve map_Kd relative to the MTL file even when libraries are
        // nested. Check the combined path against the selected OBJ directory.
        for mat in &mut materials {
            if let Some(texture) = &mut mat.diffuse_texture {
                let rel = filename.parent().unwrap_or(Path::new("")).join(&*texture);
                *texture = rel.to_string_lossy().into_owned();
            }
        }
        Ok((materials, lookup))
    })?;
    let mut materials = Vec::new();
    let mut images = Vec::new();
    let mut material_names = Vec::new();
    for m in library.context("could not load OBJ material library")? {
        let [r, g, b] = m.diffuse.unwrap_or([1.; 3]).map(|v| v.clamp(0., 1.));
        let alpha = m.dissolve.unwrap_or(1.).clamp(0., 1.);
        let albedo = if let Some(texture) = m.diffuse_texture {
            let path = local(&root, Path::new(&texture))?;
            let image = images.len();
            images.push(io::image(&io::read(&path)?)?);
            Some(Map {
                image,
                uv: 0,
                address: [AddressMode::Repeat; 2],
                nearest: false,
                minification: Default::default(),
                offset: [0.; 2],
                scale: [1.; 2],
                rotation: 0.,
            })
        } else {
            None
        };
        let roughness = (2. / (m.shininess.unwrap_or(8.).max(0.) + 2.)).sqrt();
        ensure!(
            [r, g, b, alpha, roughness].iter().all(|v| v.is_finite()),
            "invalid MTL values"
        );
        material_names.push(m.name);
        let mut material = Material {
            color: [r, g, b, alpha],
            roughness,
            metallic: 0.,
            blend: alpha < 1.,
            double_sided: true,
            ..Material::default()
        };
        material.maps[Slot::Base as usize] = albedo;
        materials.push(material);
    }
    let fallback = materials.len();
    materials.push(matte());
    material_names.push("Default".into());
    let mut nodes = Vec::new();
    let mut primitives = Vec::new();
    for part in parts {
        let m = part.mesh;
        if m.indices.is_empty() {
            continue;
        }
        let positions = m.positions.as_chunks::<3>().0.to_vec();
        let normals = (!m.normals.is_empty()).then(|| m.normals.as_chunks::<3>().0.to_vec());
        let uv = if m.texcoords.is_empty() {
            vec![[0.; 2]; positions.len()]
        } else {
            m.texcoords
                .as_chunks::<2>()
                .0
                .iter()
                .map(|v| [v[0], 1. - v[1]])
                .collect()
        };
        let material = m.material_id.unwrap_or(fallback);
        ensure!(material < materials.len(), "invalid OBJ material index");
        nodes.push(node(part.name, primitives.len()));
        primitives.push(mesh::assemble(
            positions, m.indices, uv, normals, material, None,
        )?);
    }
    ensure!(!primitives.is_empty(), "OBJ contains no faces");
    Ok(Model {
        name,
        nodes,
        primitives,
        materials,
        images,
        material_names,
        variants: vec![],
        warnings: vec![],
        rigs: vec![],
    })
}
