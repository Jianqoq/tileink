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
}
pub struct Stream {
    pub(super) image: NativeTexture,
    pub(super) count: usize,
}
impl Stream {
    /// Read current mesh-space positions for ray BVH refits. Submit every
    /// changed pose together so the host waits once, not once per primitive.
    /// # Errors
    /// All streams must be initialized and resident on the same device.
    pub fn ray_positions(streams: &[&Self]) -> Result<Vec<Vec<[f32; 3]>>, NativeError> {
        let Some(first) = streams.first() else {
            return Ok(Vec::new());
        };
        let ctx = &first.image.context;
        let mut read = ComputeBatch::new();
        for stream in streams {
            if !ctx.shares_device(&stream.image.context) {
                return Err(invalid("foreign posed ray stream"));
            }
            let id = read
                .import_texture(&stream.image)
                .map_err(NativeError::Recording)?;
            read.readback(id).map_err(NativeError::Recording)?;
        }
        let data = ctx.submit_compute(&read)?.readback()?;
        Ok(data
            .iter()
            .zip(streams)
            .map(|(bytes, s)| {
                bytes
                    .as_chunks::<48>()
                    .0
                    .iter()
                    .take(s.count)
                    .map(|row| bytemuck::pod_read_unaligned(&row[..12]))
                    .collect()
            })
            .collect())
    }

    /// Freeze one evaluated GPU pose for offline acceleration structure
    /// construction. Raster-only rendering never reads the stream back.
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
            .zip(data[0].as_chunks::<48>().0)
        {
            v.position = bytemuck::pod_read_unaligned(&row[..12]);
            v.normal = bytemuck::pod_read_unaligned(&row[16..28]);
            a.tangent = bytemuck::pod_read_unaligned(&row[32..48]);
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
            },
            receipt,
        ))
    }
    /// Allocate one reusable output per independent pose.
    /// # Errors
    /// Propagates native allocation failures.
    pub fn stream(&self) -> Result<Stream, NativeError> {
        Ok(Stream {
            count: self.count,
            image: self.atlas.context.create_texture_format(
                [768, self.count.div_ceil(256) as u32],
                1,
                false,
                F::Rgba32Float,
            )?,
        })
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
