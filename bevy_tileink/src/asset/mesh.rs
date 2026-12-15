use super::Primitive;
use anyhow::{Context, Result, bail, ensure};
use glam::Vec3;
use gltf::mesh::{Mode, Primitive as Source};
use tileink::scene3d::Vertex;

pub(crate) fn triangles(mode: Mode, raw: Vec<u32>) -> Result<Vec<u32>> {
    ensure!(raw.len() >= 3, "missing triangles");
    match mode {
        Mode::Triangles => {
            ensure!(raw.len().is_multiple_of(3), "incomplete triangle list");
            Ok(raw)
        }
        Mode::TriangleFan => Ok(raw[1..]
            .windows(2)
            .flat_map(|w| [raw[0], w[0], w[1]])
            .collect()),
        Mode::TriangleStrip => Ok(raw
            .windows(3)
            .enumerate()
            .flat_map(|(i, w)| [w[i % 2], w[1 - i % 2], w[2]])
            .collect()),
        _ => bail!("only triangle meshes, strips and fans are supported"),
    }
}

pub fn read(
    p: Source<'_>,
    buffers: &[Vec<u8>],
    materials: &[super::Material],
    mappings: Vec<(usize, usize)>,
) -> Result<Primitive> {
    let material = p.material().index().unwrap_or(materials.len() - 1);
    let reader = p.reader(|b| buffers.get(b.index()).map(Vec::as_slice));
    let positions = reader
        .read_positions()
        .context("missing POSITION")?
        .collect::<Vec<_>>();
    let count = positions.len();
    let indices = triangles(
        p.mode(),
        reader
            .read_indices()
            .map_or_else(|| (0..count as u32).collect(), |v| v.into_u32().collect()),
    )?;
    let mut attributes = vec![super::Attributes::default(); count];
    let mut uv = vec![[0.; 2]; count];
    let mut used = [false; 4];
    for id in std::iter::once(material).chain(mappings.iter().map(|m| m.1)) {
        for map in materials[id].maps.iter().flatten() {
            used[map.uv as usize] = true;
        }
    }
    for (i, required) in used.into_iter().enumerate() {
        if let Some(values) = reader.read_tex_coords(i as u32) {
            let values = values.into_f32().collect::<Vec<_>>();
            ensure!(
                values.len() == count && values.iter().flatten().all(|x| x.is_finite()),
                "invalid TEXCOORD_{i}"
            );
            if i == 0 {
                uv = values;
            } else {
                for (attr, value) in attributes.iter_mut().zip(values) {
                    attr.extra_uv[i - 1] = value;
                }
            }
        } else {
            ensure!(!required, "missing TEXCOORD_{i}");
        }
    }
    let mut colors = Vec::new();
    for set in 0.. {
        let Some(values) = reader.read_colors(set) else {
            break;
        };
        let values = values.into_rgba_f32().collect::<Vec<_>>();
        ensure!(
            values.len() == count && values.iter().flatten().all(|v| (0.0..=1.).contains(v)),
            "invalid COLOR_{set}"
        );
        if set == 0 {
            for (attr, value) in attributes.iter_mut().zip(values) {
                attr.color = value;
            }
        } else {
            colors.push(values);
        }
    }
    if let Some(values) = reader.read_tangents() {
        let values = values.collect::<Vec<_>>();
        ensure!(values.len() == count, "wrong tangent count");
        for (attr, value) in attributes.iter_mut().zip(values) {
            ensure!(
                value[3].abs() == 1. && value.iter().all(|v| v.is_finite()),
                "invalid tangent"
            );
            attr.tangent = value;
        }
    }
    // Corner splits for flat shading and mirrored UVs must duplicate every
    // skin and morph stream exactly as they duplicate the base vertex.
    let deform = reader.read_joints(0).is_some() || p.morph_targets().next().is_some();
    let mut origins = if deform {
        Some(if reader.read_normals().is_some() {
            (0..count).collect::<Vec<_>>()
        } else {
            ensure!(
                indices.iter().all(|&i| (i as usize) < count),
                "invalid triangle indices"
            );
            indices
                .as_chunks::<3>()
                .0
                .iter()
                .filter(|tri| {
                    let [a, b, c] = tri.map(|i| Vec3::from(positions[i as usize]));
                    (b - a).cross(c - a).try_normalize().is_some()
                })
                .flatten()
                .map(|&i| i as usize)
                .collect()
        })
    } else {
        None
    };
    let mut primitive = assemble(
        positions,
        indices,
        uv,
        reader.read_normals().map(Iterator::collect),
        material,
        Some((attributes, colors)),
    )?;
    primitive.variants = mappings;
    if primitive
        .attributes
        .iter()
        .all(|attr| attr.tangent[3] == 0.)
    {
        use tileink::scene3d::pbr::Slot;
        let map = std::iter::once(material)
            .chain(primitive.variants.iter().map(|v| v.1))
            .find_map(|id| {
                let mat = &materials[id];
                [Slot::Normal, Slot::CoatNormal, Slot::Anisotropy]
                    .into_iter()
                    .find_map(|s| mat.maps[s as usize])
            });
        if let Some(map) = map {
            super::tangents::generate(&mut primitive, map, origins.as_mut())?;
        }
    }
    if let Some(ids) = origins {
        primitive.bind =
            Some(super::animation::bind_mesh(&primitive, &p, buffers, count, &ids)?.into());
    }
    Ok(primitive)
}

type Streams = (Vec<super::Attributes>, Vec<Vec<[f32; 4]>>);
pub(crate) fn assemble(
    positions: Vec<[f32; 3]>,
    indices: Vec<u32>,
    uv: Vec<[f32; 2]>,
    normals: Option<Vec<[f32; 3]>>,
    material: usize,
    attributes: Option<Streams>,
) -> Result<Primitive> {
    let count = positions.len();
    ensure!(
        positions.iter().all(|p| Vec3::from(*p).is_finite()),
        "invalid position"
    );
    ensure!(
        !indices.is_empty()
            && indices.len().is_multiple_of(3)
            && indices.iter().all(|&i| (i as usize) < count),
        "invalid triangle indices"
    );
    ensure!(
        uv.len() == count && uv.iter().flatten().all(|v| v.is_finite()),
        "invalid texture coordinates"
    );

    let (mut attributes, mut colors) =
        attributes.unwrap_or_else(|| (vec![super::Attributes::default(); count], vec![]));
    let (vertices, indices) = if let Some(normals) = normals {
        ensure!(normals.len() == count, "wrong NORMAL count");
        let vertices = positions
            .into_iter()
            .zip(normals)
            .zip(uv)
            .map(|((position, normal), uv)| {
                let normal = Vec3::from(normal)
                    .try_normalize()
                    .context("invalid normal")?
                    .to_array();
                Ok(Vertex {
                    position,
                    normal,
                    uv,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        (vertices, indices)
    } else {
        // glTF requires flat normals for missing NORMAL, so shared corners
        // on different faces must split. Drop degenerate strip connectors.
        let source = std::mem::take(&mut attributes);
        let original_colors = std::mem::take(&mut colors);
        colors.resize_with(original_colors.len(), Vec::new);
        let mut vertices = Vec::with_capacity(indices.len());
        for tri in indices.as_chunks::<3>().0 {
            let [a, b, c] = tri.map(|i| Vec3::from(positions[i as usize]));
            let Some(normal) = (b - a).cross(c - a).try_normalize() else {
                continue;
            };
            for &i in tri {
                for (dst, src) in colors.iter_mut().zip(&original_colors) {
                    dst.push(src[i as usize]);
                }
                attributes.push(super::Attributes {
                    tangent: [0.; 4],
                    ..source[i as usize]
                });
                vertices.push(Vertex {
                    position: positions[i as usize],
                    normal: normal.to_array(),
                    uv: uv[i as usize],
                });
            }
        }
        ensure!(!vertices.is_empty(), "no non-degenerate triangles");
        let indices = (0..vertices.len() as u32).collect();
        (vertices, indices)
    };
    Ok(Primitive {
        bind: None,
        lods: Vec::new(),
        vertices,
        indices,
        material,
        variants: vec![],
        attributes,
        colors,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn alternating_strip_winding_and_fan_origin() {
        assert_eq!(
            triangles(Mode::TriangleStrip, vec![0, 1, 2, 3]).unwrap(),
            [0, 1, 2, 2, 1, 3]
        );
        assert_eq!(
            triangles(Mode::TriangleFan, vec![4, 1, 2, 3]).unwrap(),
            [4, 1, 2, 4, 2, 3]
        );
        assert!(triangles(Mode::Triangles, vec![1, 2, 3, 4]).is_err());
    }
}
