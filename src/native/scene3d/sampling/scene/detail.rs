//! Resident surface-driven scheduling. An opt-in heuristic changes the number
//! of independent trials, never the sampled measure or visibility function.
use super::super::{
    resident::{params, texture},
    restir::program,
};
use super::{GpuVisibility, Result, invalid};
use crate::{NativeShaderBatch, NativeTexture, ShaderPipeline};

pub(super) struct Budget {
    pub min: u32,
    output: NativeTexture,
    kernel: ShaderPipeline,
}
impl Budget {
    pub fn new(pass: &GpuVisibility, min: u32) -> Result<Self> {
        if min == 0 || min > 65536 || pass.materials().is_none() {
            return Err(invalid("detail budget needs materials and a valid minimum"));
        }
        let (d, size) = pass.extent();
        let code = super::super::resident::prelude(concat!(
            "\n// TI_SCENE_FUNCTIONS\n",
            include_str!("../../../../shaders/sampling/scene/packing.hlsli"),
            include_str!("../../../../shaders/sampling/scene/detail.hlsli")
        ));
        let kernel = program::kernel(
            size,
            &["geo", "evaluated"],
            &code,
            "",
            "if(all(p<settings.region.xy))assign_draws(p);}",
        )?;
        Ok(Self {
            min,
            kernel,
            output: texture(d, size)?,
        })
    }
    pub fn record(
        &self,
        b: &mut NativeShaderBatch,
        pass: &GpuVisibility,
        max: u32,
    ) -> Result<&NativeTexture> {
        let mut cfg = params(pass.extent().1);
        cfg[0][2] = self.min;
        cfg[0][3] = max;
        let args = [
            b.buffer(bytemuck::bytes_of(&cfg).to_vec())?,
            b.import_texture(
                pass.surfaces()
                    .ok_or_else(|| invalid("missing surface buffer"))?,
            )?,
            b.import_texture(
                pass.materials()
                    .ok_or_else(|| invalid("missing material buffer"))?,
            )?,
            b.overwrite_texture(&self.output)?,
        ];
        b.record(&self.kernel, &args)?;
        Ok(&self.output)
    }
}
