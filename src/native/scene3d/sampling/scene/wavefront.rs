//! One indirect continuation dispatch per bounce. Counters and path
//! state are private to the submission, reused between sample passes.
use super::{Result, invalid, paths::scratch};
use crate::{NativeError, NativeShaderBatch, NativeShaderResource as Res, ShaderPipeline};

pub(super) struct Queue {
    lists: [Res; 2],
    launch: [Res; 2],
    state: Res,
}
impl Queue {
    pub fn new(
        b: &mut NativeShaderBatch,
        [width, height]: [u32; 2],
        stride: u32,
        sorted: bool,
    ) -> Result<Self> {
        let n = width
            .checked_mul(height)
            .ok_or_else(|| invalid("path count overflow"))?;
        let bytes = n
            .checked_mul(stride)
            .ok_or_else(|| invalid("path arena exceeds 32-bit GPU addressing"))?;
        let len = 16 + n as usize * if sorted { 8 } else { 4 };
        Ok(Self {
            state: scratch(b, bytes as usize)?,
            lists: [scratch(b, len)?, scratch(b, len)?],
            launch: [scratch(b, 24)?, scratch(b, 24)?],
        })
    }
    pub fn bind(
        &self,
        b: &mut NativeShaderBatch,
        reset: &ShaderPipeline,
        depth: u32,
        empty: Res,
        args: &mut Vec<Res>,
    ) -> Result<()> {
        let next = depth as usize % 2;
        b.record(reset, &[self.lists[next], self.launch[next]])?;
        args.extend([
            if depth == 0 {
                empty
            } else {
                self.lists[1 - next]
            },
            self.lists[next],
            self.launch[next],
            self.state,
        ]);
        Ok(())
    }
    pub fn dispatch(&self, b: &mut NativeShaderBatch, depth: u32, shadow: bool) -> Result<()> {
        if depth > 0 {
            b.batch
                .indirect(
                    self.launch[1 - depth as usize % 2].0,
                    if shadow { 12 } else { 0 },
                )
                .map_err(NativeError::Recording)?;
        }
        Ok(())
    }
}
