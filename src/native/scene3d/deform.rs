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
mod palette;
pub use palette::{Binding, evaluate_batch};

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
    count: usize,
    required: usize,
    targets: usize,
    envelope: envelope::Envelope,
}
pub struct Stream {
    pub(super) image: NativeTexture,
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
    fn allocate(ctx: &NativeContext, count: usize, width: u32) -> Result<Self, NativeError> {
        if count == 0 || count > 256 * 16384 {
            return Err(invalid("invalid deformation vertex count"));
        }
        Ok(Self {
            bounds: std::rc::Rc::default(),
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            refinement: None,
            count,
            image: ctx.create_texture_format(
                [width, count.div_ceil(256) as u32],
                1,
                false,
                F::Rgba32Float,
            )?,
        })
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
        use glam::Vec3;
        if vertices.len() != self.count {
            return Err(invalid("pose vertex count mismatch"));
        }
        let mut min = Vec3::splat(f32::INFINITY);
        let mut max = Vec3::splat(f32::NEG_INFINITY);
        let size = (self.image.size[0] * self.image.size[1] * 16) as usize;
        let mut bytes = Vec::with_capacity(size);
        for v in vertices {
            let position = Vec3::from(v.position);
            let normal = Vec3::from(v.normal);
            if !position.is_finite() || normal.try_normalize().is_none() {
                return Err(invalid("invalid evaluated position or normal"));
            }
            min = min.min(position);
            max = max.max(position);
            bytes.extend_from_slice(bytemuck::bytes_of(&[
                position.extend(1.).to_array(),
                normal.extend(0.).to_array(),
            ]));
            if self.image.size[0] == FULL_WIDTH {
                bytes.extend_from_slice(&[0; 16]);
            }
        }
        bytes.resize(size, 0);
        let batch = ComputeBatch::with_texture_upload(&self.image, bytes)
            .map_err(NativeError::Recording)?;
        let upload = self.image.context.submit_compute(&batch)?;
        self.bounds.set(Some([min, max]));
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        if let Some(tracker) = &self.refinement {
            tracker.update(self, vertices);
        }
        Ok(upload)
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
        let id = read
            .import_texture(&self.image)
            .map_err(NativeError::Recording)?;
        read.readback(id).map_err(NativeError::Recording)?;
        let data = self.image.context.submit_compute(&read)?.readback()?;
        for ((v, a), row) in vertices
            .iter_mut()
            .zip(attributes)
            .zip(data[0].chunks_exact(self.image.size[0] as usize / 256 * 16))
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
fn pipeline(rows: u32) -> Result<ShaderPipeline, crate::ShaderError> {
    let common = include_str!("../../shaders/deform.hlsli");
    let kernel = ShaderKernel::new(
        ShaderSources {
            hlsl: Some(include_str!("../../shaders/deform.hlsl").replace("/* KERNEL */", common)),
            metal: Some(include_str!("../../shaders/deform.metal").replace("/* KERNEL */", common)),
        },
        "deform",
        [64, 1, 1],
        [
            (0, "bind_map", B::Texture),
            (1, "pose", B::ReadBuffer),
            (2, "stream_out", B::WriteTexture(F::Rgba32Float)),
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
    let f = R::Texture(F::Rgba32Float);
    ShaderPipeline::new(
        [f, R::Buffer, f, R::Buffer]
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
        let pipeline = pipeline(count.div_ceil(256) as u32).map_err(|e| invalid(&e.to_string()))?;
        let upload =
            ComputeBatch::with_texture_upload(&atlas, bytemuck::cast_slice(&table).to_vec())
                .map_err(NativeError::Recording)?;
        let receipt = ctx.submit_compute(&upload)?;
        Ok((
            Self {
                atlas,
                pipeline,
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
