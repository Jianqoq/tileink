//! MikkTSpace produces a frame per face corner. A shared position can have
//! opposite handedness on mirrored islands, so never average generated frames.
use super::Primitive;
use anyhow::{Result, ensure};
use bevy_mikktspace::{Geometry, TangentSpace};
use tileink::scene3d::pbr::Map;
struct Corners<'a> {
    mesh: &'a Primitive,
    map: Map,
    frames: Vec<[f32; 4]>,
}
impl Corners<'_> {
    fn index(&self, f: usize, v: usize) -> usize {
        self.mesh.indices[f * 3 + v] as usize
    }
}
impl Geometry for Corners<'_> {
    fn num_faces(&self) -> usize {
        self.mesh.indices.len() / 3
    }
    fn num_vertices_of_face(&self, _: usize) -> usize {
        3
    }
    fn position(&self, f: usize, v: usize) -> [f32; 3] {
        self.mesh.vertices[self.index(f, v)].position
    }
    fn normal(&self, f: usize, v: usize) -> [f32; 3] {
        self.mesh.vertices[self.index(f, v)].normal
    }
    fn tex_coord(&self, f: usize, v: usize) -> [f32; 2] {
        let i = self.index(f, v);
        let [x, y] = match self.map.uv {
            0 => self.mesh.vertices[i].uv,
            n => self.mesh.attributes[i].extra_uv[n as usize - 1],
        };
        let (s, c) = self.map.rotation.sin_cos();
        let [a, b] = self.map.scale;
        [x * a * c - y * b * s, x * a * s + y * b * c]
    }
    fn set_tangent(&mut self, space: Option<TangentSpace>, f: usize, v: usize) {
        let fallback = || {
            let t = glam::Vec3::from(self.normal(f, v)).any_orthonormal_vector();
            t.extend(1.).to_array()
        };
        let value = space
            .map(|t| t.tangent_encoded())
            .filter(|t| {
                t.iter().all(|v| v.is_finite())
                    && glam::Vec3::new(t[0], t[1], t[2]).length_squared() > 1e-10
            })
            .unwrap_or_else(fallback);
        self.frames[3 * f + v] = value;
    }
}

pub(super) fn generate(
    mesh: &mut Primitive,
    map: Map,
    mut origins: Option<&mut Vec<usize>>,
) -> Result<()> {
    let mut corners = Corners {
        frames: vec![[0.; 4]; mesh.indices.len()],
        mesh,
        map,
    };
    bevy_mikktspace::generate_tangents(&mut corners)
        .map_err(|e| anyhow::anyhow!("MikkTSpace failed: {e:?}"))?;
    let mut splits = std::collections::HashMap::new();
    let frames = corners.frames;
    for (index, tangent) in mesh.indices.iter_mut().zip(frames) {
        let old = *index as usize;
        let original = mesh.attributes[old].tangent;
        if original[3] == 0. {
            mesh.attributes[old].tangent = tangent;
        } else if original != tangent {
            ensure!(
                mesh.vertices.len() < u32::MAX as usize,
                "too many tangent splits"
            );
            *index = *splits
                .entry((*index, tangent.map(f32::to_bits)))
                .or_insert_with(|| {
                    let id = mesh.vertices.len() as u32;
                    if let Some(indices) = origins.as_mut() {
                        indices.push(indices[old]);
                    }
                    mesh.vertices.push(mesh.vertices[old]);
                    mesh.attributes.push(super::Attributes {
                        tangent,
                        ..mesh.attributes[old]
                    });
                    for set in &mut mesh.colors {
                        set.push(set[old]);
                    }
                    id
                });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tileink::scene3d::AddressMode;
    #[test]
    fn mirrored_faces_split_handedness_and_duplicate_all_color_sets() {
        let mut p = super::super::mesh::assemble(
            vec![[0., 0., 0.], [1., 0., 0.], [1., 1., 0.], [0., 1., 0.]],
            vec![0, 1, 2, 0, 2, 3],
            vec![[0., 0.], [1., 0.], [1., 1.], [1., 0.]],
            Some(vec![[0., 0., 1.]; 4]),
            0,
            None,
        )
        .unwrap();
        p.colors.push(vec![[0.3; 4]; 4]);
        let map = Map {
            image: 0,
            uv: 0,
            address: [AddressMode::Repeat; 2],
            nearest: false,
            offset: [0.; 2],
            scale: [1.; 2],
            rotation: 0.,
            minification: Default::default(),
        };
        generate(&mut p, map, None).unwrap();
        assert_eq!(p.vertices.len(), 6);
        assert_eq!(p.colors[0], vec![[0.3; 4]; 6]);
        assert_eq!(
            p.attributes[p.indices[0] as usize].tangent[3],
            -p.attributes[p.indices[3] as usize].tangent[3]
        );
    }
}
