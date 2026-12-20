use super::{Mesh, NativeContext, NativeError, Vertex, invalid};

/// Extended attributes are uploaded only for layered surface meshes. A zero
/// tangent requests a cotangent frame derived from position and UV gradients.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Attributes {
    pub tangent: [f32; 4],
    pub color: [f32; 4],
    pub extra_uv: [[f32; 2]; 3],
}
impl Default for Attributes {
    fn default() -> Self {
        Self {
            tangent: [0.; 4],
            color: [1.; 4],
            extra_uv: [[0.; 2]; 3],
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(in crate::native::scene3d) struct Packed {
    vertex: Vertex,
    attributes: Attributes,
}
const _: () = assert!(size_of::<Packed>() == 88);

pub(super) fn validate_attributes(
    vertices: &[Vertex],
    attributes: &[Attributes],
) -> Result<(), NativeError> {
    if attributes.len() != vertices.len()
        || vertices.len() > u32::MAX as usize / size_of::<Packed>()
        || attributes.iter().any(|a| {
            !a.color.iter().all(|x| (0.0..=1.).contains(x))
                || !a
                    .tangent
                    .iter()
                    .chain(a.extra_uv.iter().flatten())
                    .all(|x| x.is_finite())
        })
    {
        return Err(invalid("invalid surface mesh attributes"));
    }
    Ok(())
}
pub(in crate::native::scene3d) fn pack_vertices(
    vertices: &[Vertex],
    attributes: &[Attributes],
) -> Result<Vec<Packed>, NativeError> {
    validate_attributes(vertices, attributes)?;
    Ok(vertices
        .iter()
        .zip(attributes)
        .map(|(&vertex, &attributes)| Packed { vertex, attributes })
        .collect())
}
impl Mesh {
    /// # Errors
    /// Rejects invalid geometry or a mismatched attribute stream.
    pub fn with_attributes(
        context: &NativeContext,
        vertices: &[Vertex],
        indices: &[u32],
        attributes: &[Attributes],
    ) -> Result<Self, NativeError> {
        Self::upload(
            context,
            vertices,
            indices,
            Some(attributes),
            super::super::ClusterSource::Original,
        )
    }
}
