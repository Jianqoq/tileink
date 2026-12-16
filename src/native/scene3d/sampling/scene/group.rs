//! GPU counting sort on Morton cells. Rank, rather than the cell itself,
//! defines the partition so even coincident instances respect the hard limit.
use super::{
    NativeError, NativeShaderBatch, NativeShaderResource as Res, QueryView, Result, invalid,
};
use crate::{ShaderBindingKind as B, ShaderResourceKind as R, ShaderSources};
impl QueryView {
    pub(super) fn group(&self, b: &mut NativeShaderBatch, objects: Res) -> Result<Res> {
        let layout = self
            .map
            .assignment
            .as_ref()
            .ok_or_else(|| invalid("missing GPU partition map"))?;
        let result = Res(b
            .batch
            .import_buffer(layout, &[])
            .map_err(NativeError::Recording)?);
        if !self.map.regroup || self.motion.as_ref().is_some_and(|m| m.reuse_grouping) {
            return Ok(result);
        }
        let groups = self
            .map
            .partition
            .as_ref()
            .ok_or_else(|| invalid("missing partition dimensions"))?;
        let bins = 32768;
        let work = Res(b
            .batch
            .scratch((bins + 512 + 8) * 4)
            .map_err(NativeError::Recording)?);
        for (phase, n) in [
            bins as u32,
            groups.slots,
            groups.slots,
            bins as u32,
            64,
            groups.slots,
        ]
        .into_iter()
        .enumerate()
        {
            let meta = b.buffer(
                bytemuck::bytes_of(&[
                    phase as u32,
                    groups.slots,
                    groups.size,
                    self.keys.len() as u32,
                ])
                .to_vec(),
            )?;
            let g = n.div_ceil(64);
            let pipe = super::super::gpu::program(
                ShaderSources {
                    hlsl: Some(
                        include_str!("../../../../shaders/sampling/scene/group.hlsl").into(),
                    ),
                    metal: None,
                },
                "group_instances",
                [g.min(65535) * 8, g.div_ceil(65535) * 8],
                &[R::Buffer; 4],
                vec![
                    (0, "config", B::ReadBuffer),
                    (1, "objects", B::ReadBuffer),
                    (2, "work", B::ReadWriteBuffer),
                    (3, "assignment", B::ReadWriteBuffer),
                ],
            )
            .map_err(|e| invalid(&e.to_string()))?;
            b.record(&pipe, &[meta, objects, work, result])?;
        }
        Ok(result)
    }
}
