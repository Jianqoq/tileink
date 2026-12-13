//! A graphics pass owns raw GPU leases through the existing queue receipt.
//! No scene objects or device-owning wrappers enter the retirement list.
use super::compute::ResourceId;
#[cfg(feature = "dx12")]
pub(crate) use super::dx12::graphics::{Geometry, Pipeline, Surface};
#[cfg(feature = "metal")]
pub(crate) use super::metal::graphics::{Geometry, Pipeline, Surface};
#[cfg(feature = "vulkan")]
pub(crate) use super::vulkan::graphics::{Geometry, Pipeline, Surface};
use std::rc::Rc;

/// Keep the large block selection shader out of uncompressed scenes.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Program {
    Basic,
    Surface,
    Blocks,
    Graph,
    GraphBlocks,
}
impl Program {
    pub const fn slots(self) -> u32 {
        match self {
            Self::Basic => 1,
            Self::Surface | Self::Graph => 9,
            Self::Blocks | Self::GraphBlocks => PBR_SLOTS,
        }
    }
}
/// Data attachments store independent channels (including metallic in A).
/// They require replacement, even though their storage is also RGBA8.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct SurfaceKey {
    pub size: [u32; 2],
    pub blend: bool,
    pub samples: u32,
    pub program: Program,
    pub hdr: bool,
}

// Only immutable graphics state belongs here. Attachment dimensions change
// on resize and are deliberately absent from the bounded set of variants.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct PipelineKey {
    blend: bool,
    samples: u32,
    program: Program,
    hdr: bool,
}

#[derive(Default)]
pub(crate) struct Pipelines {
    states: std::cell::RefCell<std::collections::HashMap<PipelineKey, Rc<Pipeline>>>,
    #[cfg(feature = "metal")]
    pub(crate) libraries:
        [std::cell::OnceCell<super::metal::Object<dyn objc2_metal::MTLLibrary>>; 5],
}
impl Pipelines {
    pub(crate) fn get(
        &self,
        key: SurfaceKey,
        build: impl FnOnce() -> super::Result<Pipeline>,
    ) -> super::Result<Rc<Pipeline>> {
        let key = PipelineKey {
            blend: key.blend,
            samples: key.samples,
            program: key.program,
            hdr: key.hdr,
        };
        let mut states = self.states.borrow_mut();
        match states.entry(key) {
            std::collections::hash_map::Entry::Occupied(e) => Ok(Rc::clone(e.get())),
            std::collections::hash_map::Entry::Vacant(e) => {
                Ok(Rc::clone(e.insert(Rc::new(build()?))))
            }
        }
    }
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.states.borrow().len()
    }
}

pub(crate) type InstanceData = [[f32; 4]; 8];
pub(crate) const INSTANCE_BYTES: usize = size_of::<InstanceData>();
pub(crate) const WINDOW: usize = 128;
#[cfg(any(feature = "dx12", feature = "vulkan"))]
pub(crate) const WINDOW_BYTES: u64 = (INSTANCE_BYTES * WINDOW) as u64;
pub(crate) const INDEXED_ARGS_BYTES: usize = 5 * size_of::<u32>();

pub(crate) struct Draw {
    pub geometry: Rc<Geometry>,
    pub count: u32,
    pub stream: Option<ResourceId>,
    pub prior: Option<ResourceId>,
    pub texture: ResourceId,
    /// For GPU-driven commands a single descriptor covers a contiguous
    /// range of candidates within one uniform window.
    pub candidates: Option<std::ops::Range<u32>>,
    pub constants: InstanceData,
}
// 16 sampled images meet the Vulkan minimum. Slots 7 and 8 are vertex poses.
pub(crate) const BLOCK_SLOTS: usize = 7;
pub(crate) const PBR_SLOTS: u32 = 9 + BLOCK_SLOTS as u32;
#[derive(Clone, Copy)]
pub(crate) struct Lighting {
    pub inputs: [ResourceId; 6],
    pub pages: Option<[ResourceId; BLOCK_SLOTS]>,
}
pub(crate) struct Pass {
    pub surface: Rc<Surface>,
    /// Material table, environment, light depth, opaque refraction input,
    /// opaque camera depth and the previous transparent layer.
    pub lighting: Option<Lighting>,
    pub indirect: Option<ResourceId>,
    pub draws: Vec<Draw>,
    pub target: ResourceId,
}

impl Pass {
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub fn args_offset(&self, first: u32) -> u64 {
        self.draws
            .last()
            .and_then(|d| d.candidates.as_ref())
            .map_or(0, |s| s.end as usize)
            .next_multiple_of(WINDOW) as u64
            * INSTANCE_BYTES as u64
            + u64::from(first) * INDEXED_ARGS_BYTES as u64
    }
    /// Index each batch in a 16 KiB window (the portable Vulkan uniform
    /// range). The last block has padding so every descriptor stays in bounds.
    pub(crate) fn instances(&self) -> super::Result<Vec<InstanceData>> {
        if self.draws.len() > u32::MAX as usize / INSTANCE_BYTES {
            return Err("instance stream exceeds buffer view".into());
        }
        let mut data: Vec<_> = self.draws.iter().map(|d| d.constants).collect();
        data.resize(data.len().next_multiple_of(WINDOW), [[0.; 4]; 8]);
        Ok(data)
    }
    pub(crate) fn textures(&self, run: &TextureRun<'_>) -> impl Iterator<Item = ResourceId> {
        std::iter::once(run.texture)
            .chain(self.lighting.into_iter().flat_map(|l| l.inputs))
            .chain(
                self.lighting
                    .map(|_| run.draws[0].stream.unwrap_or(run.texture)),
            )
            .chain(self.lighting.map(|_| {
                run.draws[0]
                    .prior
                    .or(run.draws[0].stream)
                    .unwrap_or(run.texture)
            }))
            .chain(self.lighting.and_then(|l| l.pages).into_iter().flatten())
    }

    pub(crate) const fn slots(&self) -> u32 {
        match self.lighting {
            None => Program::Basic,
            Some(Lighting { pages: Some(_), .. }) => Program::Blocks,
            Some(_) => Program::Surface,
        }
        .slots()
    }

    // Keep submission order (including equal-depth ties) while binding the
    // same vertex, index and sampled resources only once per contiguous run.
    pub(crate) fn runs(&self) -> impl Iterator<Item = TextureRun<'_>> {
        self.draws
            .chunks(WINDOW)
            .flat_map(|chunk| {
                chunk.chunk_by(|a, b| {
                    a.texture == b.texture
                        && a.stream == b.stream
                        && a.prior == b.prior
                        && a.candidates
                            .as_ref()
                            .zip(b.candidates.as_ref())
                            .is_none_or(|(l, r)| l.start / WINDOW as u32 == r.start / WINDOW as u32)
                })
            })
            .map(|draws| TextureRun {
                texture: draws[0].texture,
                draws,
            })
    }
}

pub(crate) struct TextureRun<'a> {
    pub texture: ResourceId,
    draws: &'a [Draw],
}
impl<'a> TextureRun<'a> {
    // A change of LOD only replaces the mesh, not its image descriptor.
    pub fn meshes(&self) -> impl Iterator<Item = &'a [Draw]> {
        self.draws.chunk_by(|a, b| {
            a.candidates.is_none() && a.count == b.count && Rc::ptr_eq(&a.geometry, &b.geometry)
        })
    }
}
