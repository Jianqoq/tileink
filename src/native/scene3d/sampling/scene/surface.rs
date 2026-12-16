//! Reconstruct attributes at the primary hit. No additional traversal or
//! implicit derivatives across different triangles, instances, or silhouettes.
use super::{Layout, Result, SamplingDevice, invalid};
use crate::{NativeShaderBatch, NativeShaderResource as Res, NativeTexture, ShaderPipeline};

pub(super) struct Surfaces {
    pub image: NativeTexture,
    kernel: Option<(u32, ShaderPipeline)>,
}
impl Surfaces {
    pub fn new(d: &SamplingDevice, size: [u32; 2]) -> Result<Self> {
        if size
            .iter()
            .any(|v| *v > d.context.capabilities().max_texture_dimension / 3)
        {
            return Err(invalid("surface atlas too large"));
        }
        Ok(Self {
            image: super::super::resident::texture(d, size.map(|x| x * 3))?,
            kernel: None,
        })
    }
    pub fn record(
        &mut self,
        b: &mut NativeShaderBatch,
        size: [u32; 2],
        layout: Layout,
        inputs: &[Res],
    ) -> Result<()> {
        if self.kernel.as_ref().is_none_or(|(m, _)| *m < layout.meshes) {
            let code = super::super::resident::prelude(concat!(
                "\n// TI_SCENE_FUNCTIONS\n",
                include_str!("../../../../shaders/sampling/scene/surface.hlsli")
            ));
            let kernel = super::super::restir::program::indexed_kernel(
                size,
                &["raw_data", "visibility", "mesh_buffers", "objects"],
                &code,
                "",
                "if(all(p<settings.region.xy))surface(p);}",
                layout,
            )?;
            self.kernel = Some((layout.meshes, kernel));
        }
        let mut args = inputs.to_vec();
        args.push(b.overwrite_texture(&self.image)?);
        b.record(
            &self
                .kernel
                .as_ref()
                .ok_or_else(|| invalid("missing surface pipeline"))?
                .1,
            &args,
        )
    }
}
