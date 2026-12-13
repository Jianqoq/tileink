use crate::asset::{Attributes, Primitive, mesh::assemble};
use anyhow::{Result, bail, ensure};
use bevy_mesh::{Mesh, PrimitiveTopology, VertexAttributeValues as Values};

/// Route procedural and game meshes through the importer's validated triangle
/// path, including flat normal generation for unindexed geometry.
pub fn primitive(mesh: &Mesh, material: usize) -> Result<Primitive> {
    let Values::Float32x3(p) = mesh.try_attribute(Mesh::ATTRIBUTE_POSITION)? else {
        bail!("expected float3 positions")
    };
    let n = p.len();
    let mut indices: Vec<u32> = match mesh.try_indices_option()? {
        Some(i) => i.iter().map(|v| v as u32).collect(),
        None => (0..n as u32).collect(),
    };
    match mesh.primitive_topology() {
        PrimitiveTopology::TriangleList => {}
        PrimitiveTopology::TriangleStrip => {
            indices = indices
                .windows(3)
                .enumerate()
                .flat_map(|(i, v)| [v[i % 2], v[1 - i % 2], v[2]])
                .collect()
        }
        _ => bail!("expected triangle topology"),
    }
    let normals = match mesh.attribute(Mesh::ATTRIBUTE_NORMAL) {
        Some(Values::Float32x3(v)) => Some(v.clone()),
        None => None,
        _ => bail!("invalid normals"),
    };
    let uv = match mesh.attribute(Mesh::ATTRIBUTE_UV_0) {
        Some(Values::Float32x2(v)) => v.clone(),
        None => vec![[0.; 2]; n],
        _ => bail!("invalid UVs"),
    };
    let mut attrs = vec![Attributes::default(); n];
    for key in [
        Mesh::ATTRIBUTE_UV_1,
        Mesh::ATTRIBUTE_TANGENT,
        Mesh::ATTRIBUTE_COLOR,
    ] {
        if let Some(values) = mesh.attribute(key) {
            ensure!(values.len() == n, "mismatched attribute count");
            for (i, a) in attrs.iter_mut().enumerate() {
                match values {
                    Values::Float32x2(v) if key.id == Mesh::ATTRIBUTE_UV_1.id => {
                        a.extra_uv[0] = v[i]
                    }
                    Values::Float32x4(v) if key.id == Mesh::ATTRIBUTE_TANGENT.id => {
                        a.tangent = v[i]
                    }
                    Values::Float32x4(v) if key.id == Mesh::ATTRIBUTE_COLOR.id => {
                        a.color = v[i].map(|x| x.clamp(0., 1.))
                    }
                    _ => bail!("invalid attribute format"),
                }
                ensure!(
                    a.extra_uv[0]
                        .iter()
                        .chain(&a.tangent)
                        .chain(&a.color)
                        .all(|x| x.is_finite()),
                    "nonfinite mesh attribute"
                );
            }
        }
    }
    let animated = mesh.contains_attribute(Mesh::ATTRIBUTE_JOINT_INDEX) || mesh.has_morph_targets();
    let mut primitive = assemble(
        p.clone(),
        indices,
        uv,
        normals,
        material,
        Some((attrs, vec![])),
    )?;
    if animated {
        ensure!(
            mesh.contains_attribute(Mesh::ATTRIBUTE_NORMAL),
            "animated Mesh3d needs a normal stream"
        );
        primitive.bind = Some(mesh.clone().into());
    }
    Ok(primitive)
}
