//! Precompile only the material variants a scene is about to use. Size is
//! deliberately excluded so moving a viewport between screens reuses work.
use super::*;
#[derive(Clone, Copy, Default)]
pub struct MaterialPipeline {
    pub graph: bool,
    pub blocks: bool,
    pub hdr: bool,
    pub msaa: super::super::Msaa,
}
impl NativeContext {
    /// Schedule a wake-up after all previously requested material jobs.
    /// Called on the compiler thread. Enqueue a message to the owner thread.
    pub fn after_material_warmup(&self, wake: impl FnOnce() + Send + 'static) {
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        self.pipelines.notify(wake);
        #[cfg(feature = "metal")]
        wake();
    }
}
impl Atlas {
    /// Request the single-sample support passes and actual output variant.
    /// The atlas decides whether the program needs block texture bindings.
    ///
    /// # Errors
    /// Returns device support, worker startup and shader creation errors.
    pub fn prepare_graph(
        &self,
        ctx: &NativeContext,
        msaa: super::super::Msaa,
        hdr: bool,
        warp: bool,
    ) -> Result<bool, NativeError> {
        let base = MaterialPipeline {
            graph: true,
            blocks: self.has_blocks(),
            ..Default::default()
        };
        let mut ready = base.prepare(ctx)?;
        if hdr || msaa != super::super::Msaa::Off {
            ready &= MaterialPipeline { hdr, msaa, ..base }.prepare(ctx)?;
        }
        if warp && (!hdr || msaa != super::super::Msaa::Off) {
            ready &= MaterialPipeline { hdr: true, ..base }.prepare(ctx)?;
        }
        Ok(ready)
    }
}
impl MaterialPipeline {
    pub(super) const fn program(self) -> graphics::Program {
        match (self.graph, self.blocks) {
            (false, false) => graphics::Program::Surface,
            (false, true) => graphics::Program::Blocks,
            (true, false) => graphics::Program::Graph,
            (true, true) => graphics::Program::GraphBlocks,
        }
    }
    /// Returns false while the worker is compiling. Exact renders can
    /// immediately consume a pending job and wait for that specific result.
    /// Metal uses its synchronous library cache on demand.
    ///
    /// # Errors
    /// Returns unsupported sample counts or compiler and driver failures.
    pub fn prepare(self, ctx: &NativeContext) -> Result<bool, NativeError> {
        if !ctx.supports_msaa(self.msaa) {
            return Err(invalid("unsupported warmup sample count"));
        }
        #[cfg(feature = "metal")]
        return Ok(true);
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        ctx.pipelines
            .prepare(
                &ctx.adapter,
                graphics::SurfaceKey {
                    guides: false,
                    size: [1, 1],
                    blend: false,
                    hdr: self.hdr,
                    samples: self.msaa.samples(),
                    program: self.program(),
                },
            )
            .map_err(NativeError::Recording)
    }
}
