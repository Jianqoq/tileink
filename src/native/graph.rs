//! Reusable explicit-order frame plans. Scene data and parameters stay
//! outside the plan, so a camera change does not trigger compilation.
mod composite;
use super::{
    NativeContext, NativeError, NativeSubmission, NativeTexture,
    runtime::compute::{ComputeBatch, TextureCopy},
};
use crate::ShaderPipeline;

/// Imported slots are supplied in declaration order on every execution.
/// Internal textures have the current frame extent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GraphResource {
    Imported,
    /// The allocation survives between frames, e.g. a retained UI target.
    Persistent,
    /// Storage can be reused after the final reader. Contents are undefined on entry.
    Temporary,
}

/// Explicit single-queue stages. Composite and copy are executed by Tileink.
/// The caller records the remaining passes using the supplied resources.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GraphStage {
    Graphics,
    Canvas,
    Compute,
    /// Premultiplied source-over, ordered inputs [background, foreground].
    Composite,
    Copy,
}

#[derive(Clone, Debug)]
pub struct GraphPass {
    pub stage: GraphStage,
    pub reads: Vec<usize>,
    pub output: usize,
}

pub struct PassBindings<'a> {
    pub index: usize,
    pub stage: GraphStage,
    pub inputs: &'a [&'a NativeTexture],
    pub output: &'a NativeTexture,
}

#[derive(Clone, Copy)]
enum Slot {
    Import(usize),
    Owned(usize),
}

struct Plan {
    slots: Vec<Slot>,
    imports: usize,
    allocations: usize,
    initial_reads: Vec<usize>,
}

fn invalid(message: &str) -> NativeError {
    NativeError::Recording(message.into())
}

impl Plan {
    fn compile(resources: &[GraphResource], passes: &[GraphPass]) -> Result<Self, NativeError> {
        let n = resources.len();
        if passes.is_empty() {
            return Err(invalid("empty render graph"));
        }
        let mut writers = vec![None; n];
        let mut last_use = vec![0; n];
        for (i, pass) in passes.iter().enumerate() {
            if pass.output >= n || pass.reads.iter().any(|&r| r >= n || r == pass.output) {
                return Err(invalid(
                    "graph resource index or read/write feedback is invalid",
                ));
            }
            if writers[pass.output].replace(i).is_some() {
                return Err(invalid("graph slots must have one writer per frame"));
            }
            if matches!(pass.stage, GraphStage::Copy) && pass.reads.len() != 1
                || matches!(pass.stage, GraphStage::Composite) && pass.reads.len() != 2
            {
                return Err(invalid("wrong number of graph pass inputs"));
            }
            last_use[pass.output] = i;
            for &r in &pass.reads {
                last_use[r] = i;
            }
        }
        let mut initial_reads = Vec::new();
        for (i, pass) in passes.iter().enumerate() {
            for &r in &pass.reads {
                match writers[r] {
                    Some(w) if w >= i => return Err(invalid("cyclic or forward graph dependency")),
                    None if resources[r] != GraphResource::Imported => {
                        return Err(invalid("uninitialized internal graph resource"));
                    }
                    None => initial_reads.push(r),
                    _ => {}
                }
            }
        }
        let mut imports = 0;
        let mut allocations = 0;
        let mut slots = Vec::with_capacity(n);
        for (index, resource) in resources.iter().enumerate() {
            if *resource == GraphResource::Imported {
                slots.push(Slot::Import(imports));
                imports += 1;
            } else {
                if writers[index].is_none() {
                    return Err(invalid("internal graph slot has no producer"));
                }
                slots.push(Slot::Owned(0));
            }
        }
        // Intervals are visited in producer order. Only fully disjoint
        // temporary intervals of the same extent/format/usage share storage.
        let mut temporaries: Vec<(usize, usize)> = Vec::new();
        for (i, pass) in passes.iter().enumerate() {
            let out = pass.output;
            if resources[out] == GraphResource::Imported {
                continue;
            }
            if resources[out] == GraphResource::Temporary {
                if let Some((end, id)) = temporaries.iter_mut().find(|(end, _)| *end < i) {
                    *end = last_use[out];
                    slots[out] = Slot::Owned(*id);
                    continue;
                }
                temporaries.push((last_use[out], allocations));
            }
            slots[out] = Slot::Owned(allocations);
            allocations += 1;
        }
        Ok(Self {
            slots,
            imports,
            allocations,
            initial_reads,
        })
    }
}

/// All slots are RGBA8. This plan does not reorder or drop externally visible
/// operations. Each accepted submission independently owns its GPU resources.
pub struct RenderGraph {
    context: NativeContext,
    plan: Plan,
    passes: Vec<GraphPass>,
    storage: Vec<NativeTexture>,
    composite: Option<ShaderPipeline>,
    extent: [u32; 2],
}

impl RenderGraph {
    // Deferred lighting owns only scratch attachments. A new material list
    // changes the read edges, but not the scratch layout or pass kinds.
    pub(super) fn rebind_transient_passes(
        &mut self,
        resources: &[GraphResource],
        passes: Vec<GraphPass>,
    ) -> Result<(), NativeError> {
        let plan = Plan::compile(resources, &passes)?;
        if plan.allocations != self.plan.allocations
            || resources.contains(&GraphResource::Persistent)
            || !self
                .passes
                .iter()
                .map(|p| p.stage)
                .eq(passes.iter().map(|p| p.stage))
        {
            return Err(invalid("incompatible graph attachment layout"));
        }
        self.passes = passes;
        self.plan = plan;
        Ok(())
    }

    /// # Errors
    /// Rejects invalid access declarations before allocating frame storage.
    pub fn new(
        context: &NativeContext,
        resources: &[GraphResource],
        passes: Vec<GraphPass>,
    ) -> Result<Self, NativeError> {
        let plan = Plan::compile(resources, &passes)?;
        Ok(Self {
            context: context.clone(),
            plan,
            passes,
            storage: Vec::new(),
            composite: None,
            extent: [0; 2],
        })
    }

    /// # Errors
    /// Rejects invalid devices, aliases, uninitialized imports and dimensions
    /// before recording. Callbacks must submit their declared accesses on this
    /// context. A failed pass stops execution and retires the accepted prefix.
    /// Already submitted writes remain visible. Retry starts at the first pass.
    pub fn execute(
        &mut self,
        size: [u32; 2],
        imports: &[&NativeTexture],
        mut submit: impl FnMut(PassBindings<'_>) -> Result<NativeSubmission, NativeError>,
    ) -> Result<Vec<NativeSubmission>, NativeError> {
        if imports.len() != self.plan.imports || size.contains(&0) {
            return Err(invalid("invalid graph imports or extent"));
        }
        // A callback may have retained a clone of last frame's output. When
        // reusing storage its contents cannot also be an independent input.
        let mut allocations = rustc_hash::FxHashSet::default();
        allocations.reserve(imports.len() + self.storage.len());
        if size == self.extent {
            allocations.extend(self.storage.iter().map(NativeTexture::allocation_id));
        }
        for t in imports {
            if !self.context.adapter.same_device(&t.context.adapter)
                || t.array
                || t.format != crate::ShaderTextureFormat::Rgba8Unorm
                || !allocations.insert(t.allocation_id())
            {
                return Err(invalid("foreign, unsupported or aliased graph import"));
            }
        }
        // Validate the host handoff before replacing persistent history. An
        // old swapchain target during resize must leave the last plan usable.
        let imported = |slot: usize| match self.plan.slots[slot] {
            Slot::Import(i) => Some(imports[i]),
            Slot::Owned(_) => None,
        };
        if self
            .plan
            .initial_reads
            .iter()
            .any(|&r| imported(r).is_none_or(|texture| !texture.state.initialized.get()))
        {
            return Err(invalid("uninitialized graph input"));
        }
        let mismatch = |slot| imported(slot).is_some_and(|t| t.size != size);
        for pass in &self.passes {
            if mismatch(pass.output)
                || matches!(pass.stage, GraphStage::Composite | GraphStage::Copy)
                    && pass.reads.iter().copied().any(mismatch)
            {
                return Err(invalid("graph attachment size mismatch"));
            }
        }
        if self.extent != size {
            let storage = std::iter::repeat_with(|| self.context.create_texture(size[0], size[1]))
                .take(self.plan.allocations)
                .collect::<Result<_, _>>()?;
            let composite = if self.passes.iter().any(|p| p.stage == GraphStage::Composite) {
                Some(composite::pipeline(size).map_err(NativeError::Recording)?)
            } else {
                None
            };
            self.storage = storage;
            self.composite = composite;
            self.extent = size;
        }
        let texture = |slot: usize| match self.plan.slots[slot] {
            Slot::Import(i) => imports[i],
            Slot::Owned(i) => &self.storage[i],
        };
        let mut receipts = Vec::with_capacity(self.passes.len());
        let mut inputs = Vec::new();
        let recorded = self
            .passes
            .iter()
            .enumerate()
            .try_for_each(|(index, pass)| {
                inputs.clear();
                inputs.extend(pass.reads.iter().copied().map(texture));
                let output = texture(pass.output);
                let receipt = match pass.stage {
                    GraphStage::Copy => copy(&self.context, inputs[0], output)?,
                    GraphStage::Composite => composite::submit(
                        &self.context,
                        self.composite
                            .as_ref()
                            .ok_or_else(|| invalid("missing composite pipeline"))?,
                        inputs[0],
                        inputs[1],
                        output,
                    )?,
                    stage => submit(PassBindings {
                        index,
                        stage,
                        inputs: &inputs,
                        output,
                    })?,
                };
                let same_device = receipt.belongs_to(&self.context);
                receipts.push(receipt);
                if !same_device {
                    return Err(invalid("expected a submission on the graph context"));
                }
                if !output.state.initialized.get() {
                    return Err(invalid("graph pass did not initialize its output"));
                }
                Ok(())
            });
        if let Err(error) = recorded {
            // A dropped ticket cannot retire a pending frame. Retire every
            // accepted submission, even if one completion itself fails.
            let mut failure = error;
            for receipt in receipts {
                if let Err(e) = receipt.wait() {
                    failure = e;
                }
            }
            return Err(failure);
        }
        Ok(receipts)
    }
}
fn copy(
    context: &NativeContext,
    src: &NativeTexture,
    dst: &NativeTexture,
) -> Result<NativeSubmission, NativeError> {
    let mut batch = ComputeBatch::new();
    let source = batch.import_texture(src).map_err(NativeError::Recording)?;
    let destination = batch.import_texture(dst).map_err(NativeError::Recording)?;
    batch
        .copy_texture(TextureCopy {
            source,
            destination,
            source_origin: [0; 3],
            destination_origin: [0; 3],
            extent: [src.size[0], src.size[1], 1],
        })
        .map_err(NativeError::Recording)?;
    context.submit_compute(&batch)
}

#[cfg(test)]
mod tests;
