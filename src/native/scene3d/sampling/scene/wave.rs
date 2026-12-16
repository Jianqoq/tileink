//! Compact and classify one wave of continuation rays without reading a
//! counter on the host. One indirect dispatch consumes both classes.
use super::{QueryKernel, QueryView, Result, invalid};
use crate::{
    NativeError, NativeShaderBatch, NativeShaderResource as Res, NativeTexture,
    ShaderBindingKind as B, ShaderPipeline, ShaderResourceKind as R, ShaderSources,
    ShaderTextureFormat as F,
};
pub(super) struct Queue {
    size: [u32; 2],
    enqueue: ShaderPipeline,
    finish: ShaderPipeline,
    trace: QueryKernel,
}
impl Queue {
    pub fn new(size: [u32; 2]) -> Result<Self> {
        use super::super::gpu::program;
        let tex = R::Texture(F::Rgba32Float);
        let enqueue = program(
            ShaderSources {
                hlsl: Some(include_str!("../../../../shaders/sampling/scene/enqueue.hlsl").into()),
                metal: None,
            },
            "enqueue",
            size,
            &[R::Buffer, tex, R::Buffer, R::Buffer, tex],
            vec![
                (0, "config", B::ReadBuffer),
                (1, "rays", B::Texture),
                (2, "counters", B::ReadWriteBuffer),
                (3, "queue", B::ReadWriteBuffer),
                (4, "result", B::WriteTexture(F::Rgba32Float)),
            ],
        )
        .map_err(|e| invalid(&e.to_string()))?;
        let finish = program(
            ShaderSources {
                hlsl: Some(include_str!("../../../../shaders/sampling/scene/dispatch.hlsl").into()),
                metal: None,
            },
            "finish_queue",
            [8, 8],
            &[R::Buffer; 3],
            vec![
                (0, "counters", B::ReadBuffer),
                (1, "queue", B::ReadWriteBuffer),
                (2, "arguments", B::ReadWriteBuffer),
            ],
        )
        .map_err(|e| invalid(&e.to_string()))?;
        Ok(Self {
            size,
            enqueue,
            finish,
            trace: QueryKernel::default(),
        })
    }
    pub fn record(
        &mut self,
        b: &mut NativeShaderBatch,
        scene: &QueryView,
        rays: &NativeTexture,
        dst: &NativeTexture,
        mask: u8,
        split: f32,
    ) -> Result<()> {
        let [w, h] = self.size;
        let config = b.buffer(bytemuck::bytes_of(&[w, h, split.to_bits(), 0]).to_vec())?;
        let input = b.import_texture(rays)?;
        let counters = b.buffer(bytemuck::bytes_of(&[0u32, 0, w, h]).to_vec())?;
        let scratch = Res(b
            .batch
            .scratch(16 + 4 * w as usize * h as usize)
            .map_err(NativeError::Recording)?);
        let arguments = Res(b.batch.scratch(12).map_err(NativeError::Recording)?);
        let output = b.overwrite_texture(dst)?;
        b.record(&self.enqueue, &[config, input, counters, scratch, output])?;
        b.record(&self.finish, &[counters, scratch, arguments])?;
        let resources = scene.bind(b)?;
        let kernel = self.trace.compile(scene, self.size, false, true)?;
        // One indirect command. Both classes start at a group boundary.
        let mut cfg = super::super::resident::params(self.size);
        cfg[0][2] = u32::from(mask);
        let mut args = vec![b.buffer(bytemuck::bytes_of(&cfg).to_vec())?, input, scratch];
        args.extend_from_slice(&resources);
        args.push(output);
        b.record(kernel, &args)?;
        b.batch
            .indirect(arguments.0, 0)
            .map_err(NativeError::Recording)?;
        Ok(())
    }
}
