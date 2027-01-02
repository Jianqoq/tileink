//! Choose a CLAS layout from bind coordinates. The normal mesh upload keeps
//! bounded metadata. An explicit spatial upload also stores per-cluster indices.
use super::{Geometry, MegaGeometrySettings, Mesh, NativeError, Vec3, Vertex, invalid};
use crate::native::runtime::ray::cluster::TRIANGLES;
use std::rc::Rc;

const MIN: usize = 8;
const GROUP: usize = TRIANGLES as usize;
const SAMPLES: usize = 16;
const LEVELS: usize = (GROUP / MIN).ilog2() as usize + 1;

/// Meshoptimizer can rotate triangles and can emit identical faces in
/// either order. Pop the next source ID for each unordered triple. Material,
/// winding, corner order and pose gathering still use the original indices.
pub(super) fn spatial(
    vertices: &[Vertex],
    indices: &[u32],
    settings: MegaGeometrySettings,
) -> Result<Vec<u32>, NativeError> {
    let view =
        meshopt::VertexDataAdapter::new(bytemuck::cast_slice(vertices), size_of::<Vertex>(), 0)
            .map_err(|e| invalid(&e.to_string()))?;
    let mut heads = rustc_hash::FxHashMap::default();
    let key = |mut face: [u32; 3]| {
        face.sort_unstable();
        face
    };
    let mut labels = Vec::with_capacity(indices.len() / 3);
    for (i, &face) in indices.as_chunks::<3>().0.iter().enumerate() {
        labels.push(heads.insert(key(face), i as u32).unwrap_or(u32::MAX));
    }
    let (verts, min, max) = settings.meshlet_limits(MIN);
    let groups = meshopt::build_meshlets_spatial(indices, &view, verts, min, max, 0.2);
    let mut id = 0;
    for meshlet in groups.iter() {
        for chunk in meshlet
            .triangles
            .as_chunks::<3>()
            .0
            .chunks(settings.cluster_triangles as usize)
        {
            for &face in chunk {
                let face = key(face.map(|i| meshlet.vertices[i as usize]));
                let Some(head) = heads.get_mut(&face).filter(|p| **p != u32::MAX) else {
                    return Err(invalid("invalid face in spatial ray partition"));
                };
                let index = *head as usize;
                *head = labels[index];
                labels[index] = id;
            }
            id += 1;
        }
    }
    if heads.values().any(|&i| i != u32::MAX) {
        return Err(invalid("incomplete spatial ray partition"));
    }
    Ok(labels)
}

impl Mesh {
    /// Prepare compact spatial groups once, before uploading the bind mesh.
    /// Both ray modes still receive the same original triangles.
    /// # Errors
    /// Rejects malformed input, incomplete partitions and allocation failures.
    pub fn with_spatial_ray_clusters(
        context: &super::NativeContext,
        vertices: &[Vertex],
        indices: &[u32],
        attributes: Option<&[super::pbr::Attributes]>,
    ) -> Result<Self, NativeError> {
        Self::upload(
            context,
            vertices,
            indices,
            attributes,
            super::ClusterSource::Spatial,
        )
    }

    /// Prepare a ray variant of an already resident mesh. The GPU vertex
    /// allocation (including any custom shading attributes) is shared. The
    /// caller supplies the same bind vertices and triangle list as at upload.
    /// Keep using the original mesh for virtualized raster passes.
    /// # Errors
    /// Returns an error for invalid inputs, mismatched sizes or failed uploads.
    pub fn spatial_ray_variant(
        &self,
        vertices: &[Vertex],
        indices: &[u32],
    ) -> Result<Self, NativeError> {
        if vertices.len() != self.vertices || indices.len() != self.count as usize {
            return Err(invalid("incompatible spatial ray mesh"));
        }
        Self::validate(vertices, indices)?;
        let labels = spatial(vertices, indices, self.context.mega_geometry_settings())?;
        let (partition, data) = super::super::runtime::ray::cluster::Partition::create(
            indices,
            &labels,
            self.opacity_faces.as_deref(),
        )
        .map_err(NativeError::Recording)?;
        let source = self.exact()?;
        let geometry = self
            .context
            .adapter
            .upload_indices(&source, bytemuck::cast_slice(&data))
            .map_err(NativeError::Recording)?;
        geometry.account(&self.context.mega_geometry.geometry);
        Ok(Self {
            pages: None,
            geometry: Geometry::Fixed(Rc::new(geometry)),
            context: self.context.clone(),
            count: self.count,
            bounds: self.bounds,
            extended: self.extended,
            vertices: self.vertices,
            usable_faces: self.usable_faces,
            uv_pattern: self.uv_pattern,
            opacity_faces: self.opacity_faces.clone(),
            opacity_charts: self.opacity_charts.clone(),
            primitive_id: self.primitive_id,
            cluster_width: TRIANGLES,
            ray_partition: Some(partition),
            lod: self.lod.clone(),
            pose_levels: self.pose_levels.clone(),
            emitter_bounds: self.emitter_bounds.clone(),
            #[cfg(feature = "dx12")]
            closed_box_faces: None,
            #[cfg(feature = "dx12")]
            ray_cuts: None,
            software: self
                .software
                .as_ref()
                .map(|source| Rc::new(source.reindexed(&data))),
        })
    }
}

pub(super) fn choose(vertices: &[Vertex], indices: &[u32]) -> u32 {
    let groups = indices.len() / (3 * GROUP);
    if groups == 0 {
        return TRIANGLES;
    }
    // Compare the sum of cluster box areas at each width. Sample at most
    // 1024 triangles once, without storing positions or a per-face remap.
    let mut cost = [0.0_f64; LEVELS];
    let samples = groups.min(SAMPLES);
    for i in 0..samples {
        let start = (i * (groups - 1) / (samples - 1).max(1)) * 3 * GROUP;
        let mut boxes = [(Vec3::INFINITY, Vec3::NEG_INFINITY); GROUP / MIN];
        for ((lo, hi), chunk) in boxes
            .iter_mut()
            .zip(indices[start..].as_chunks::<{ 3 * MIN }>().0)
        {
            for &v in chunk {
                let p = Vec3::from(vertices[v as usize].position);
                *lo = lo.min(p);
                *hi = hi.max(p);
            }
        }
        for (level, total) in cost.iter_mut().enumerate() {
            for j in 0..(boxes.len() >> level) {
                if level > 0 {
                    let (a, b) = boxes[j * 2];
                    let (c, d) = boxes[j * 2 + 1];
                    boxes[j] = (a.min(c), b.max(d));
                }
                let (lo, hi) = boxes[j];
                let [x, y, z] = (hi.as_dvec3() - lo.as_dvec3()).to_array();
                *total += x * y + y * z + z * x;
            }
        }
    }
    // A smaller cluster adds another header and BLAS reference. Prefer
    // the wider layout unless a subdivision at least halves box area.
    let mut best = LEVELS - 1;
    for i in (0..best).rev() {
        if 2.0 * cost[i] < cost[best] {
            best = i;
        }
    }
    (MIN << best) as u32
}

#[test]
fn spatial_partition_keeps_each_copy_of_coincident_faces() {
    let vertices = [[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]].map(|position| Vertex {
        position,
        normal: [0., 0., 1.],
        uv: [0.; 2],
    });
    // The same triangle, rotated and with reversed winding, spans several
    // clusters. Looking up just one ID per triple would overwrite faces.
    let indices = [0, 1, 2, 1, 2, 0, 0, 2, 1].repeat(GROUP);
    let labels = spatial(
        &vertices,
        &indices,
        MegaGeometrySettings {
            cluster_triangles: GROUP as u32,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(labels.len(), GROUP * 3);
    let mut sizes = vec![0; labels.len()];
    for label in labels {
        sizes[label as usize] += 1;
    }
    assert!(sizes.iter().all(|&size| size <= GROUP));
    assert!(sizes.iter().filter(|&&size| size > 0).count() >= 3);
}

#[test]
fn cluster_width_splits_disjoint_runs_but_keeps_compact_surfaces() {
    let mut v = Vec::new();
    let mut indices = Vec::new();
    for i in 0..GROUP {
        for (x, y) in [(0., 0.), (1., 0.), (0., 1.)] {
            indices.push(v.len() as u32);
            v.push(Vertex {
                position: [i as f32 + x, y, 0.],
                normal: [0., 0., 1.],
                uv: [0.; 2],
            });
        }
    }
    assert_eq!(choose(&v, &indices), TRIANGLES);
    for (j, vertex) in v.iter_mut().enumerate() {
        vertex.position[1] += ((j / (3 * MIN)) % 2) as f32 * 100.;
    }
    assert_eq!(choose(&v, &indices), MIN as u32);
    assert_eq!(choose(&v, &indices[..3]), TRIANGLES);
}
