//! Diagnostic views consume actual pipeline outputs in the original submission.
use super::{
    NativeError, NativeShaderBatch, NativeShaderResource as Res, QueryView, Result, SamplingDevice,
    invalid,
};
use crate::{
    NativeTexture, ShaderBindingKind as B, ShaderPipeline, ShaderResourceKind as R, ShaderSources,
    ShaderTextureFormat as F,
};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum DebugView {
    Instance,
    Primitive,
    Mesh,
    Partition,
    Depth,
    GeometricNormal,
    Barycentrics,
    Motion,
    Position,
    ShadingNormal,
    Tangent,
    VertexColor,
    Uv,
    Footprint,
    BaseColor,
    Metallic,
    Roughness,
    NormalMap,
    Material,
    Transmission,
}
impl DebugView {
    pub(super) fn validate(self, surface: bool, material: bool) -> Result<()> {
        if (!surface && (self as u32) >= Self::ShadingNormal as u32)
            || (!material && (self as u32) >= Self::BaseColor as u32)
        {
            return Err(invalid("enable the required surface/material stage first"));
        }
        Ok(())
    }
}
pub(super) struct Diagnostic {
    pub image: NativeTexture,
    pub view: DebugView,
    pipe: ShaderPipeline,
}
impl Diagnostic {
    pub fn new(d: &SamplingDevice, size: [u32; 2], view: DebugView) -> Result<Self> {
        let texture = R::Texture(F::Rgba32Float);
        let pipe = super::super::gpu::program(
            ShaderSources {
                hlsl: Some(
                    concat!(
                        include_str!("../../../../shaders/sampling/scene/packing.hlsli"),
                        include_str!("../../../../shaders/sampling/scene/diagnostic.hlsl")
                    )
                    .into(),
                ),
                metal: None,
            },
            "inspect",
            size,
            &[R::Buffer, R::Buffer, R::Buffer, texture, texture, texture],
            vec![
                (0, "config", B::ReadBuffer),
                (1, "objects", B::ReadBuffer),
                (2, "assignment", B::ReadBuffer),
                (3, "visibility", B::Texture),
                (4, "source", B::Texture),
                (5, "display", B::WriteTexture(F::Rgba32Float)),
            ],
        )
        .map_err(|e| invalid(&e.to_string()))?;
        Ok(Self {
            image: super::super::resident::texture(d, size)?,
            view,
            pipe,
        })
    }
    pub fn record(
        &self,
        b: &mut NativeShaderBatch,
        scene: &QueryView,
        hits: Res,
        objects: Res,
        surface: Option<&NativeTexture>,
        material: Option<&NativeTexture>,
    ) -> Result<()> {
        let partition = scene
            .map
            .partition
            .as_ref()
            .and(scene.map.assignment.as_ref());
        let config = b.buffer(
            bytemuck::bytes_of(&[
                self.view as u32,
                u32::from(partition.is_some()),
                u32::from(material.is_some_and(|m| m.size().0 == 2 * self.image.size().0)),
                0,
            ])
            .to_vec(),
        )?;
        let groups = if let Some(p) = partition {
            Res(b.batch.read_buffer(p).map_err(NativeError::Recording)?)
        } else {
            config
        };
        let stage = if self.view as u32 >= DebugView::BaseColor as u32 {
            material
        } else {
            surface
        };
        let data = stage
            .map(|s| b.import_texture(s))
            .transpose()?
            .unwrap_or(hits);
        let dst = b.overwrite_texture(&self.image)?;
        b.record(&self.pipe, &[config, objects, groups, hits, data, dst])
    }
}
