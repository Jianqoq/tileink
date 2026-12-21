//! An animated source keeps its original vertex IDs through every refinement.
//! The GPU writes positions and normals once. A level changes only the indices.
use super::{Attributes, NativeContext, NativeError, Vertex, invalid};
use crate::native::scene3d::{ClusterSource, Mesh};
use glam::Vec3;
use std::rc::Rc;

mod projection;
mod resident;
mod ribbons;
pub use projection::PoseView;
pub use resident::{PoseSource, ResidentPose};

pub(in crate::native::scene3d) struct MeshLevels {
    pub(in crate::native::scene3d) floor: f32,
    pub(in crate::native::scene3d) levels: Vec<(f32, Mesh)>,
}

/// One complete indexed approximation of a deformed source.
///
/// Indices address
/// the original vertex stream, including UV and hard-normal splits. The
/// error is in local units and must include deformation over the clip.
pub struct PoseLevel {
    pub indices: Vec<u32>,
    pub error: f32,
}

impl Mesh {
    /// Upload a full mesh and successively coarser index buffers sharing
    /// its immutable vertices. Bind a stream through `LodChain::with_stream`
    /// and set the scene pixel tolerance. No stream or zero tolerance keeps
    /// the original triangles. A level must preserve the material domain.
    ///
    /// # Errors
    /// Rejects invalid indices, non-increasing errors, non-decreasing
    /// triangle counts, invalid vertices or a failed device allocation.
    pub fn with_pose_levels(
        context: &NativeContext,
        vertices: &[Vertex],
        indices: &[u32],
        attributes: Option<&[Attributes]>,
        levels: &[PoseLevel],
    ) -> Result<Self, NativeError> {
        Self::attach_levels(context, vertices, indices, attributes, 0., levels)
    }

    fn attach_levels(
        context: &NativeContext,
        vertices: &[Vertex],
        indices: &[u32],
        attributes: Option<&[Attributes]>,
        floor: f32,
        levels: &[PoseLevel],
    ) -> Result<Self, NativeError> {
        validate_steps(indices, floor, levels)?;
        let mut original = Self::upload(
            context,
            vertices,
            indices,
            attributes,
            ClusterSource::SharedPage(None, None),
        )?;
        if !levels.is_empty() || floor > 0. {
            let bind = original.exact()?;
            let origin = Rc::default();
            original.lod = Some(Rc::clone(&origin));
            let mut meshes = Vec::with_capacity(levels.len());
            for level in levels {
                let mut mesh = Self::upload(
                    context,
                    vertices,
                    &level.indices,
                    attributes,
                    ClusterSource::SharedPage(None, Some(&bind)),
                )?;
                if mesh.usable_faces == 0 {
                    return Err(invalid("empty posed LOD surface"));
                }
                mesh.lod = Some(Rc::clone(&origin));
                meshes.push((level.error, mesh));
            }
            original.pose_levels = Some(Rc::new(MeshLevels {
                floor,
                levels: meshes,
            }));
        }
        Ok(original)
    }
}

fn validate_steps(
    indices: &[u32],
    mut error: f32,
    levels: &[PoseLevel],
) -> Result<(), NativeError> {
    let mut count = indices.len();
    for level in levels {
        if !level.error.is_finite()
            || level.error <= error
            || level.indices.is_empty()
            || level.indices.len() >= count
            || !level.indices.len().is_multiple_of(3)
        {
            return Err(invalid("invalid posed LOD sequence"));
        }
        error = level.error;
        count = level.indices.len();
    }
    Ok(())
}

fn area(vertices: &[Vertex], indices: &[u32]) -> f64 {
    indices
        .as_chunks::<3>()
        .0
        .iter()
        .map(|t| {
            let [a, b, c] = t.map(|i| Vec3::from(vertices[i as usize].position));
            f64::from((b - a).cross(c - a).length())
        })
        .sum()
}

/// Generate index-only levels once at bind time.
///
/// Deformation scale is the
/// caller's conservative multiplier for local simplification errors over
/// the intended animation. Use [`Mesh::with_pose_levels`] with authored
/// error bounds for arbitrary shaders with discontinuous motion.
///
/// # Errors
/// Returns an error for invalid geometry or a non-finite scale below one.
pub fn simplify_pose(
    vertices: &[Vertex],
    indices: &[u32],
    deformation_scale: f32,
) -> Result<Vec<PoseLevel>, NativeError> {
    Mesh::validate(vertices, indices)?;
    if !deformation_scale.is_finite() || deformation_scale < 1. {
        return Err(invalid("invalid pose error scale"));
    }
    if let Some(levels) = ribbons::simplify(vertices, indices, deformation_scale) {
        return Ok(levels);
    }
    let view =
        meshopt::VertexDataAdapter::new(bytemuck::cast_slice(vertices), size_of::<Vertex>(), 0)
            .map_err(|e| invalid(&e.to_string()))?;
    let extent = meshopt::simplify_scale(&view);
    if !extent.is_finite() || extent <= 0. {
        return Ok(Vec::new());
    }
    let reference = area(vertices, indices);
    let mut levels = Vec::<PoseLevel>::new();
    let mut values = Vec::with_capacity(5 * vertices.len());
    for v in vertices {
        values.extend(v.normal);
        values.extend(v.uv);
    }
    let weights = [0.0025, 0.0025, 0.0025, 0.004, 0.004];
    let locks = vec![false; vertices.len()];
    let options = meshopt::SimplifyOptions::LockBorder
        | meshopt::SimplifyOptions::Regularize
        | meshopt::SimplifyOptions::ErrorAbsolute;
    let mut accumulated = 0.;
    for relative in [0.0002, 0.0006, 0.002, 0.006, 0.02] {
        let source = levels.last().map_or(indices, |l| l.indices.as_slice());
        if source.len() < 12 {
            break;
        }
        let mut residual = 0.;
        let next = meshopt::simplify_with_attributes_and_locks(
            source,
            &view,
            &values,
            &weights,
            size_of::<[f32; 5]>(),
            &locks,
            source.len() / 12 * 3,
            relative * extent,
            options,
            Some(&mut residual),
        );
        if next.is_empty() || !residual.is_finite() {
            break;
        }
        if next.len() * 10 > source.len() * 9 {
            continue;
        }
        // Collapsing a thin tube to its centerline may have little quadric
        // cost while removing a substantial amount of shadowing surface.
        if (area(vertices, &next) - reference).abs() > 0.065 * reference {
            break;
        }
        accumulated += residual.max(extent * f32::EPSILON);
        let error = accumulated * deformation_scale;
        if !error.is_finite() {
            break;
        }
        levels.push(PoseLevel {
            indices: next,
            error,
        });
    }
    Ok(levels)
}
