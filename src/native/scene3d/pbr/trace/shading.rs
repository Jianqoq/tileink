//! Keep one attribute record per original vertex. BVH construction reorders
//! faces and drops degenerates, so retain source indices for both traversals.
use super::{NativeError, Vertex, invalid};
use crate::scene3d::pbr::Attributes;

pub(super) struct Shading {
    pub words: Vec<[f32; 4]>,
    pub corners: Vec<[u32; 3]>,
    pub stride: u32,
}

impl Shading {
    pub fn build(
        vertices: &[Vertex],
        indices: &[u32],
        attrs: Option<&[Attributes]>,
    ) -> Result<Self, NativeError> {
        if attrs.is_some_and(|a| a.len() != vertices.len()) {
            return Err(invalid("ray attribute count mismatch"));
        }
        let stride = if attrs.is_some() { 5 } else { 2 };
        let mut words = Vec::with_capacity(vertices.len() * stride);
        for (i, v) in vertices.iter().enumerate() {
            let [x, y, z] = v.normal;
            words.push([x, y, z, 0.]);
            let [u, v] = v.uv;
            if let Some(a) = attrs {
                let a = a[i];
                let [[s, t], [p, q], [r, b]] = a.extra_uv;
                words.extend([[u, v, s, t], [p, q, r, b], a.color, a.tangent]);
            } else {
                words.push([u, v, 0., 0.]);
            }
        }
        if words.iter().flatten().any(|x| !x.is_finite()) {
            return Err(invalid("nonfinite ray attributes"));
        }
        Ok(Self {
            words,
            corners: indices.as_chunks::<3>().0.to_vec(),
            stride: stride as u32,
        })
    }
}
