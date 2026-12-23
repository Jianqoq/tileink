use super::{
    Geometry, Mesh, NativeContext, NativeError, Vertex, graphics, triangle_numbers, visibility,
};
#[cfg(any(feature = "dx12", feature = "vulkan"))]
use super::{Rc, ray_clusters};

// Everything needed after retiring the immutable vertex and index slices.
// Device creation stays on the renderer thread even for a worker-decoded mesh.
pub(super) struct MeshLayout {
    count: u32,
    vertices: usize,
    bounds: visibility::Bounds,
    usable_faces: usize,
    primitive_id: graphics::PrimitiveId,
    uv_pattern: u32,
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub(super) opacity_faces: Option<Box<[u8]>>,
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    cluster_width: u32,
    extended: bool,
}

impl MeshLayout {
    pub(super) const fn valid_size(vertices: usize, indices: usize) -> bool {
        vertices > 0
            && indices > 0
            && indices.is_multiple_of(3)
            && vertices <= u32::MAX as usize / size_of::<Vertex>()
            && indices <= u32::MAX as usize / size_of::<u32>()
    }

    pub(super) fn inspect(
        vertices: &[Vertex],
        indices: &[u32],
        extended: bool,
        allow_faces: bool,
    ) -> Result<Self, NativeError> {
        Mesh::validate(vertices, indices)?;
        Ok(Self::new(
            vertices,
            indices,
            extended,
            allow_faces,
            Self::measure(vertices, indices),
        ))
    }

    fn measure(vertices: &[Vertex], indices: &[u32]) -> (visibility::Bounds, usize) {
        (
            visibility::Bounds::from_indexed(vertices, indices),
            Mesh::usable_faces(vertices, indices),
        )
    }

    // Runs inside the stream's bounded worker pool. Check every index in
    // its own block before access, including across split triangle lists.
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub(super) fn decode(
        vertices: &[Vertex],
        indices: &[u32],
        allow_faces: bool,
    ) -> Result<Self, String> {
        use rayon::prelude::*;
        if !Self::valid_size(vertices.len(), indices.len()) {
            return Err("invalid streamed geometry size".into());
        }
        let (valid, measured) = rayon::join(
            || {
                vertices
                    .par_chunks(4096)
                    .all(|v| v.iter().all(Mesh::valid_vertex))
            },
            || {
                indices
                    .par_chunks(4096 * 3)
                    .map(|block| {
                        if block.iter().any(|&i| i as usize >= vertices.len()) {
                            return Err(String::from("invalid streamed vertex index"));
                        }
                        Ok(Self::measure(vertices, block))
                    })
                    .try_reduce_with(|(a, x), (b, y)| Ok((a.union(b), x + y)))
            },
        );
        if !valid {
            return Err("invalid streamed vertex".into());
        }
        let result = measured.ok_or("empty streamed mesh")??;
        if result.1 == 0 {
            return Err("streamed ray mesh has no usable triangles".into());
        }
        Ok(Self::new(vertices, indices, false, allow_faces, result))
    }

    fn new(
        vertices: &[Vertex],
        indices: &[u32],
        extended: bool,
        allow_faces: bool,
        (bounds, usable_faces): (visibility::Bounds, usize),
    ) -> Self {
        let (uv_pattern, opacity_faces) = if extended {
            (0, None)
        } else {
            Mesh::opacity_layout(vertices, indices, allow_faces)
        };
        #[cfg(feature = "metal")]
        let _ = opacity_faces;
        Self {
            count: indices.len() as u32,
            vertices: vertices.len(),
            bounds,
            usable_faces,
            primitive_id: if extended {
                graphics::PrimitiveId::Hardware
            } else {
                triangle_numbers(indices)
            },
            uv_pattern,
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            opacity_faces,
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            cluster_width: ray_clusters::choose(vertices, indices),
            extended,
        }
    }

    pub(super) fn finish(self, context: &NativeContext, geometry: Geometry) -> Mesh {
        Mesh {
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            pages: None,
            geometry,
            context: context.clone(),
            count: self.count,
            bounds: self.bounds,
            vertices: self.vertices,
            usable_faces: self.usable_faces,
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            cluster_width: self
                .cluster_width
                .min(context.mega_geometry_settings().implicit_width()),
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            ray_partition: None,
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            lod: None,
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            pose_levels: None,
            primitive_id: self.primitive_id,
            uv_pattern: self.uv_pattern,
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            opacity_faces: self.opacity_faces.map(Rc::from),
            extended: self.extended,
        }
    }
}

#[cfg(all(test, any(feature = "dx12", feature = "vulkan")))]
mod tests {
    use super::*;

    #[test]
    fn worker_metadata_matches_normal_mesh_across_blocks() -> Result<(), Box<dyn std::error::Error>>
    {
        let mut vertices = [
            [-2., 1., 0.],
            [2., 2., -1.],
            [0., 5., 3.],
            [0., 0., -8.],
            [50.; 3],
        ]
        .map(|position| Vertex {
            position,
            normal: [0., 1., 0.],
            uv: [0.; 2],
        });
        vertices[3].uv = [1., 1.];
        let mut indices = [0, 1, 2].repeat(4096);
        indices.extend_from_slice(&[2, 1, 3, 1, 1, 1]);
        let pool = rayon::ThreadPoolBuilder::new().num_threads(2).build()?;
        let decode = |v: &[Vertex], i: &[u32]| pool.install(|| MeshLayout::decode(v, i, true));
        let original = MeshLayout::inspect(&vertices, &indices, false, true)?;
        let streamed = decode(&vertices, &indices)?;
        assert_eq!(streamed.usable_faces, 4097);
        assert_eq!(original.usable_faces, streamed.usable_faces);
        assert_eq!(original.bounds.extents(), streamed.bounds.extents());
        assert_eq!(original.uv_pattern, streamed.uv_pattern);
        assert_eq!(original.opacity_faces, streamed.opacity_faces);
        assert_eq!(original.cluster_width, streamed.cluster_width);
        assert!(original.primitive_id == streamed.primitive_id);
        assert!(decode(&vertices, &[0, 0, 0]).is_err());
        indices.push(0);
        assert!(decode(&vertices, &indices).is_err());
        indices.pop();
        let i = indices.len() - 1;
        indices[i] = 5;
        assert!(decode(&vertices, &indices).is_err());
        indices[i] = 1;
        vertices[4].uv[1] = f32::INFINITY;
        assert!(decode(&vertices, &indices).is_err());
        Ok(())
    }
}
