//! A bind atlas is immutable. An output stream belongs to one posed instance
//! and may be sampled by multiple views on the same ordered native queue.
use super::{
    ComputeBatch, Mat4, NativeContext, NativeError, NativeSubmission, NativeTexture, Vertex,
    invalid, pbr::Attributes,
};
use crate::{
    NativeShaderBatch, NativeShaderResource, ShaderBinding, ShaderBindingKind as B, ShaderDispatch,
    ShaderKernel, ShaderPass, ShaderPipeline, ShaderResource, ShaderResourceKind as R,
    ShaderSources, ShaderTextureFormat as F,
};

mod envelope;
#[cfg(any(feature = "dx12", feature = "vulkan"))]
mod levels;
#[cfg(any(feature = "dx12", feature = "vulkan"))]
pub(super) use levels::MeshLevels;
#[cfg(any(feature = "dx12", feature = "vulkan"))]
pub use levels::{PoseLevel, PoseSource, PoseView, ResidentPose, simplify_pose};
mod palette;
mod procedural;
mod surface;
mod upload;
pub use palette::{Binding, evaluate_batch};
pub use procedural::{GpuDestination, GpuOutput, evaluate_gpu, evaluate_gpu_resident};
pub use upload::VertexUploads;

#[derive(Clone, Copy, Default)]
pub struct Influence {
    pub joints: [u16; 4],
    pub weights: [f32; 4],
}
#[derive(Clone, Copy, Default)]
pub struct MorphDelta {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub tangent: [f32; 3],
}
#[derive(Default, Clone, PartialEq)]
pub struct Pose {
    /// Joint globals, in skin index order. Procedural poses can use identity bind offsets.
    pub joints: Vec<Mat4>,
    pub inverse_mesh: Mat4,
    pub inverse_bind: Vec<Mat4>,
    pub weights: Vec<f32>,
}
pub struct Deformer {
    atlas: NativeTexture,
    pipeline: ShaderPipeline,
    vertices: std::cell::OnceCell<Result<ShaderPipeline, crate::ShaderError>>,
    count: usize,
    required: usize,
    targets: usize,
    envelope: envelope::Envelope,
}
pub struct Stream {
    pub(super) context: NativeContext,
    pub(super) storage: std::rc::Rc<crate::native::runtime::pose::Storage>,
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub(super) refinement: Option<super::pbr::virtual_geometry::shared::Tracking>,
    pub(super) count: usize,
    pub(super) bounds: std::rc::Rc<std::cell::Cell<Option<[glam::Vec3; 2]>>>,
}
// Rows always contain 256 vertices. GPU deformers write an additional
// tangent texel, while external positions and normals need only two.
const FULL_WIDTH: u32 = 3 * 256;
const EVALUATED_WIDTH: u32 = 2 * 256;
impl Stream {
    /// Maximum number of vertices in one deformation atlas.
    pub const MAX_VERTICES: usize = 256 * 16384;

    fn allocate(ctx: &NativeContext, count: usize, width: u32) -> Result<Self, NativeError> {
        if count == 0 || count > Self::MAX_VERTICES {
            return Err(invalid("invalid deformation vertex count"));
        }
        Ok(Self {
            bounds: std::rc::Rc::default(),
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            refinement: None,
            count,
            context: ctx.clone(),
            storage: std::rc::Rc::new(crate::native::runtime::pose::Storage::new(
                ctx.create_texture_format(
                    [width, count.div_ceil(256) as u32],
                    1,
                    false,
                    F::Rgba32Float,
                )?,
            )),
        })
    }

    /// The fixed number of vertices in this stream, excluding row padding.
    pub const fn vertex_count(&self) -> usize {
        self.count
    }

    /// Start a fixed-topology stream from an externally evaluated mesh.
    /// Keep this stream and its bind mesh alive across adjacent frames.
    /// # Errors
    /// Rejects empty, oversized or malformed poses and device failures.
    pub fn from_vertices(
        ctx: &NativeContext,
        vertices: &[Vertex],
    ) -> Result<(Self, NativeSubmission), NativeError> {
        Self::upload(ctx, vertices, FULL_WIDTH)
    }

    /// Upload an externally evaluated mesh with positions and normals only.
    /// Equivalent to [`Self::from_vertices`] for drawing, updates and snapshots.
    /// This compact stream cannot be a GPU [`Deformer`] output.
    /// # Errors
    /// Rejects empty, oversized or malformed poses and device failures.
    pub fn from_evaluated_vertices(
        ctx: &NativeContext,
        vertices: &[Vertex],
    ) -> Result<(Self, NativeSubmission), NativeError> {
        Self::upload(ctx, vertices, EVALUATED_WIDTH)
    }

    fn upload(
        ctx: &NativeContext,
        vertices: &[Vertex],
        width: u32,
    ) -> Result<(Self, NativeSubmission), NativeError> {
        let stream = Self::allocate(ctx, vertices.len(), width)?;
        let upload = stream.update_vertices(vertices)?;
        Ok((stream, upload))
    }

    /// Replace positions and normals in bind vertex order on the native queue.
    /// UVs and indices stay on the bind mesh. Tangents are derived from gradients.
    /// The caller must start a new stream if the vertex correspondence changes.
    /// # Errors
    /// Rejects mismatched counts, invalid positions or normals and upload failures.
    pub fn update_vertices(&self, vertices: &[Vertex]) -> Result<NativeSubmission, NativeError> {
        VertexUploads::default().submit(&[(self, vertices)])
    }

    /// Read back one evaluated GPU pose. Drawing the mesh does not require a readback.
    /// # Errors
    /// Fails on mismatched source streams or a device readback error.
    pub fn snapshot(
        &self,
        vertices: &mut [Vertex],
        attributes: &mut [Attributes],
    ) -> Result<(), NativeError> {
        if vertices.len() != self.count || attributes.len() != self.count {
            return Err(invalid("pose snapshot vertex count mismatch"));
        }
        let mut read = ComputeBatch::new();
        // Both layouts have the same packed rows. A diagnostic readback
        // must not allocate a raster mirror or change the next writer.
        let id = if let Some(vertices) = self.storage.current(&self.context) {
            read.read_buffer(&vertices)
        } else {
            read.import_texture(&self.storage.target(&self.context)?)
        }
        .map_err(NativeError::Recording)?;
        read.readback(id).map_err(NativeError::Recording)?;
        let data = self.context.submit_compute(&read)?.readback()?;
        for ((v, a), row) in vertices
            .iter_mut()
            .zip(attributes)
            .zip(data[0].chunks_exact(self.storage.size[0] as usize / 256 * 16))
        {
            v.position = bytemuck::pod_read_unaligned(&row[..12]);
            v.normal = bytemuck::pod_read_unaligned(&row[16..28]);
            a.tangent = row
                .get(32..48)
                .map_or([0.; 4], bytemuck::pod_read_unaligned);
        }
        Ok(())
    }
}
// One header followed by four weights per vector. Bucket counts keep
// shader variants bounded while a pure skeleton only needs a single row.
const fn pose_rows(targets: usize) -> usize {
    (1 + targets.div_ceil(4)).next_power_of_two()
}
fn pipeline(rows: u32, targets: usize, linear: bool) -> Result<ShaderPipeline, crate::ShaderError> {
    let params = pose_rows(targets);
    let common = include_str!("../../shaders/deform.hlsli");
    let f = R::Texture(F::Rgba32Float);
    let (binding, output) = if linear {
        (B::ReadWriteBuffer, R::Buffer)
    } else {
        (B::WriteTexture(F::Rgba32Float), f)
    };
    let kernel = ShaderKernel::new(
        ShaderSources {
            hlsl: Some(
                include_str!("../../shaders/deform.hlsl")
                    .replace("TI_LINEAR", if linear { "1" } else { "0" })
                    .replace("TI_POSE_ROWS", &params.to_string())
                    .replace("/* KERNEL */", common),
            ),
            metal: (!linear).then(|| {
                include_str!("../../shaders/deform.metal").replace("/* KERNEL */", common)
            }),
        },
        "deform",
        [64, 1, 1],
        [
            (0, "bind_map", B::Texture),
            (1, "pose", B::Uniform((16 * params) as u32)),
            (2, "stream_out", binding),
            (3, "palette", B::ReadBuffer),
        ]
        .into_iter()
        .map(|(slot, name, kind)| ShaderBinding {
            slot,
            name: name.into(),
            kind,
        })
        .collect(),
    )?;
    ShaderPipeline::new(
        [f, R::Buffer, output, R::Buffer]
            .into_iter()
            .enumerate()
            .map(|(index, kind)| ShaderResource::External { index, kind })
            .collect(),
        vec![ShaderPass {
            kernel,
            bindings: vec![(0, 0), (1, 1), (2, 2), (3, 3)],
            dispatch: ShaderDispatch::Groups([4, rows, 1]),
        }],
    )
}
impl Deformer {
    /// Upload bind data once. Morph deltas are target-major in vertex order.
    /// # Errors
    /// Rejects invalid counts, nonfinite data or unsupported texture extents.
    pub fn upload(
        ctx: &NativeContext,
        vertices: &[Vertex],
        attrs: &[Attributes],
        skin: &[Influence],
        morph: &[MorphDelta],
    ) -> Result<(Self, NativeSubmission), NativeError> {
        let count = vertices.len();
        if count == 0
            || attrs.len() != count
            || (!skin.is_empty() && skin.len() != count)
            || !morph.len().is_multiple_of(count)
            || morph.len() / count > 256
            || count * 5 + morph.len() * 3 > 1024 * 16384
        {
            return Err(invalid("invalid deformation stream lengths"));
        }
        let mut table =
            Vec::<[f32; 4]>::with_capacity((count * 5 + 3 * morph.len()).next_multiple_of(1024));
        let mut required = 0;
        for (i, v) in vertices.iter().enumerate() {
            let influence = skin.get(i).copied().unwrap_or_default();
            for (j, w) in influence.joints.into_iter().zip(influence.weights) {
                if w < 0. {
                    return Err(invalid("negative joint weight"));
                }
                if w > 0. {
                    required = required.max(j as usize + 1);
                }
            }
            table.extend([
                glam::Vec3::from(v.position).extend(1.).to_array(),
                glam::Vec3::from(v.normal).extend(0.).to_array(),
                attrs[i].tangent,
                influence.joints.map(f32::from),
                influence.weights,
            ]);
        }
        for d in morph {
            for v in [d.position, d.normal, d.tangent] {
                table.push(glam::Vec3::from(v).extend(0.).to_array());
            }
        }
        if table.iter().flatten().any(|v| !v.is_finite()) {
            return Err(invalid("nonfinite deformation data"));
        }
        table.resize(table.len().next_multiple_of(1024), [0.; 4]);
        let atlas = ctx.create_texture_format(
            [1024, (table.len() / 1024) as u32],
            1,
            false,
            F::Rgba32Float,
        )?;
        let pipeline = pipeline(count.div_ceil(256) as u32, morph.len() / count, false)
            .map_err(|e| invalid(&e.to_string()))?;
        let upload =
            ComputeBatch::with_texture_upload(&atlas, bytemuck::cast_slice(&table).to_vec())
                .map_err(NativeError::Recording)?;
        let receipt = ctx.submit_compute(&upload)?;
        Ok((
            Self {
                atlas,
                pipeline,
                vertices: std::cell::OnceCell::new(),
                count,
                required,
                targets: morph.len() / count,
                envelope: envelope::Envelope::new(vertices, morph),
            },
            receipt,
        ))
    }
    /// Allocate one reusable output per independent pose.
    /// # Errors
    /// Propagates native allocation failures.
    pub fn stream(&self) -> Result<Stream, NativeError> {
        Stream::allocate(&self.atlas.context, self.count, FULL_WIDTH)
    }
    /// Submit an isolated pose. Use `evaluate_batch` to share submission and
    /// matrix composition across multiple outputs.
    /// # Errors
    /// Rejects incomplete palettes and incompatible destinations.
    pub fn evaluate(&self, pose: &Pose, stream: &Stream) -> Result<NativeSubmission, NativeError> {
        evaluate_batch(&[Binding {
            deformer: self,
            pose,
            output: stream,
        }])
    }
}
