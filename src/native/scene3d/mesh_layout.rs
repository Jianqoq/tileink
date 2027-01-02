use super::{
    Geometry, Mesh, NativeContext, NativeError, Vertex, graphics, triangle_numbers, visibility,
};
#[cfg(any(feature = "dx12", feature = "vulkan"))]
use super::{Rc, ray_clusters};

// The compact UV lookup only needs inline ray queries. Pose-specific
// corner tables, on the other hand, are consumed by the micromap baker.
#[derive(Clone, Copy)]
pub(super) struct CutoutSupport {
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    indexed_uvs: bool,
    micromaps: bool,
}
impl CutoutSupport {
    pub(super) fn new(context: &NativeContext) -> Self {
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        {
            Self {
                indexed_uvs: context.adapter.ray_queries(),
                micromaps: context.adapter.opacity_micromaps(),
            }
        }
        #[cfg(feature = "metal")]
        {
            let _ = context;
            Self { micromaps: false }
        }
    }
}

// Everything needed after retiring the immutable vertex and index slices.
// Device creation stays on the renderer thread even for a worker-decoded mesh.
pub(super) struct MeshLayout {
    count: u32,
    vertices: usize,
    bounds: visibility::Bounds,
    usable_faces: usize,
    primitive_id: graphics::PrimitiveId,
    uv_pattern: u32,
    #[cfg(feature = "dx12")]
    closed_box_faces: Option<[u16; 6]>,
    #[cfg(feature = "dx12")]
    ray_cuts: Option<Box<[crate::native::runtime::ray::organization::Cut]>>,
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub(super) opacity_faces: Option<Box<[u8]>>,
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    opacity_charts: Option<crate::native::runtime::ray::opacity::charts::Charts>,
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
        cutouts: CutoutSupport,
    ) -> Result<Self, NativeError> {
        Mesh::validate(vertices, indices)?;
        Ok(Self::new(
            vertices,
            indices,
            extended,
            cutouts,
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
        cutouts: CutoutSupport,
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
        Ok(Self::new(vertices, indices, false, cutouts, result))
    }

    fn new(
        vertices: &[Vertex],
        indices: &[u32],
        extended: bool,
        cutouts: CutoutSupport,
        (bounds, usable_faces): (visibility::Bounds, usize),
    ) -> Self {
        let (uv_pattern, opacity_faces) = if extended {
            (0, None)
        } else {
            Mesh::opacity_layout(vertices, indices, cutouts.micromaps)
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
            #[cfg(feature = "dx12")]
            closed_box_faces: super::sealed_box::faces(vertices, indices, bounds.extents()),
            #[cfg(feature = "dx12")]
            ray_cuts: crate::native::runtime::ray::organization::split(indices, |i| {
                glam::Vec3::from(vertices[i as usize].position)
            }),
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            opacity_faces,
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            opacity_charts: if cutouts.indexed_uvs && !extended {
                crate::native::runtime::ray::opacity::charts::Charts::collect(
                    indices.as_chunks::<3>().0,
                    size_of::<Vertex>(),
                    |i| vertices[i as usize].uv,
                )
            } else {
                None
            },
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
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            software: None,
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            emitter_bounds: None,
            #[cfg(feature = "dx12")]
            closed_box_faces: self.closed_box_faces,
            #[cfg(feature = "dx12")]
            ray_cuts: self.ray_cuts.map(Rc::from),
            primitive_id: self.primitive_id,
            uv_pattern: self.uv_pattern,
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            opacity_faces: self.opacity_faces.map(Rc::from),
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            opacity_charts: self.opacity_charts.map(Rc::new),
            extended: self.extended,
        }
    }

    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub(super) fn cache_unit_alpha_uvs(&mut self, vertices: &[Vertex], indices: &[u32]) {
        self.opacity_charts = crate::native::runtime::ray::opacity::charts::Charts::collect(
            indices.as_chunks::<3>().0,
            size_of::<Vertex>(),
            |i| vertices[i as usize].uv,
        );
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
        let cutouts = CutoutSupport {
            indexed_uvs: true,
            micromaps: true,
        };
        let decode = |v: &[Vertex], i: &[u32]| pool.install(|| MeshLayout::decode(v, i, cutouts));
        let original = MeshLayout::inspect(&vertices, &indices, false, cutouts)?;
        let streamed = decode(&vertices, &indices)?;
        assert_eq!(streamed.usable_faces, 4097);
        assert_eq!(original.usable_faces, streamed.usable_faces);
        assert_eq!(original.bounds.extents(), streamed.bounds.extents());
        assert_eq!(original.uv_pattern, streamed.uv_pattern);
        assert_eq!(original.opacity_faces, streamed.opacity_faces);
        assert_eq!(original.cluster_width, streamed.cluster_width);
        let mut original_uvs = vec![];
        original
            .opacity_charts
            .as_ref()
            .unwrap()
            .append(&mut original_uvs);
        let mut streamed_uvs = vec![];
        streamed
            .opacity_charts
            .as_ref()
            .unwrap()
            .append(&mut streamed_uvs);
        assert_eq!(original_uvs, streamed_uvs);
        let no_omm = CutoutSupport {
            indexed_uvs: true,
            micromaps: false,
        };
        let query_only = pool.install(|| MeshLayout::decode(&vertices, &indices, no_omm))?;
        assert!(query_only.opacity_faces.is_none());
        let mut query_uvs = vec![];
        query_only.opacity_charts.unwrap().append(&mut query_uvs);
        assert_eq!(original_uvs, query_uvs);
        let raster = CutoutSupport {
            indexed_uvs: false,
            micromaps: false,
        };
        assert!(
            MeshLayout::inspect(&vertices, &indices, false, raster)?
                .opacity_charts
                .is_none()
        );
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
