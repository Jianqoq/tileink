//! Indexed UV sphere shared by the material and geometry references.
use std::f32::consts::{PI, TAU};
use tileink::{
    NativeContext, NativeError,
    scene3d::{Mesh, Vertex},
};

pub fn sphere(ctx: &NativeContext, segments: u32) -> Result<Mesh, NativeError> {
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    assert!(segments >= 4 && segments.is_multiple_of(2));
    for ring in 0..=segments / 2 {
        let v = ring as f32 / (segments / 2) as f32;
        let (r, y) = (v * PI).sin_cos();
        for segment in 0..=segments {
            let u = segment as f32 / segments as f32;
            let (z, x) = (u * TAU).sin_cos();
            let normal = [x * r, y, z * r];
            vertices.push(Vertex {
                position: normal,
                normal,
                uv: [u, v],
            });
            if ring > 0 && segment > 0 {
                let i = ring * (segments + 1) + segment;
                let j = i - segments - 1;
                indices.extend_from_slice(&[j - 1, i - 1, j, j, i - 1, i]);
            }
        }
    }
    Mesh::new(ctx, &vertices, &indices)
}
