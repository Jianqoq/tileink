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
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    Resolve,
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    ResolveBlocks,
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    ResolveFixed,
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    ResolveFixedBlocks,
}
impl Program {
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    #[allow(
        clippy::large_include_file,
        reason = "Build-validated program pairs are also the authoritative disk cache identity."
    )]
    const fn stages(self, guides: bool) -> (&'static [u8], &'static [u8]) {
        macro_rules! shader {
            ($file:literal) => {{
                #[cfg(feature = "dx12")]
                let code = include_bytes!(concat!(env!("OUT_DIR"), "/", $file, ".dxil"));
                #[cfg(feature = "vulkan")]
                let code = include_bytes!(concat!(env!("OUT_DIR"), "/", $file, ".spirv"));
                code as &[u8]
            }};
        }
        let vertex = if matches!(self, Self::Basic) {
            shader!("vertex_main")
        } else if matches!(
            self,
            Self::Resolve | Self::ResolveBlocks | Self::ResolveFixed | Self::ResolveFixedBlocks
        ) {
            shader!("resolve_vertex_main")
        } else {
            shader!("surface_vertex_main")
        };
        let fragment = if guides {
            match self {
                Self::Basic => unreachable!(),
                Self::Surface => shader!("surface_guides_fragment_main"),
                Self::Blocks => shader!("blocks_guides_fragment_main"),
                Self::Graph => shader!("graph_guides_fragment_main"),
                Self::GraphBlocks => shader!("graph_blocks_guides_fragment_main"),
                Self::Resolve => shader!("resolve_guides_fragment_main"),
                Self::ResolveBlocks => shader!("resolve_blocks_guides_fragment_main"),
                Self::ResolveFixed => shader!("resolve_fixed_guides_fragment_main"),
                Self::ResolveFixedBlocks => shader!("resolve_fixed_blocks_guides_fragment_main"),
            }
        } else {
            match self {
                Self::Basic => shader!("fragment_main"),
                Self::Surface => shader!("surface_fragment_main"),
                Self::Blocks => shader!("blocks_fragment_main"),
                Self::Graph => shader!("graph_fragment_main"),
                Self::GraphBlocks => shader!("graph_blocks_fragment_main"),
                Self::Resolve => shader!("resolve_fragment_main"),
                Self::ResolveBlocks => shader!("resolve_blocks_fragment_main"),
                Self::ResolveFixed => shader!("resolve_fixed_fragment_main"),
                Self::ResolveFixedBlocks => shader!("resolve_fixed_blocks_fragment_main"),
            }
        };
        (vertex, fragment)
    }
    pub const fn slots(self) -> u32 {
        match self {
            Self::Basic => 1,
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            Self::Resolve | Self::ResolveFixed => 9,
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            Self::ResolveBlocks | Self::ResolveFixedBlocks => PBR_SLOTS,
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
    /// A single-sample normal buffer and two independent FP16 reflectances.
    pub guides: bool,
}

#[cfg(any(feature = "dx12", feature = "vulkan"))]
impl SurfaceKey {
    pub(super) const fn colors(self) -> u32 {
        if self.guides { 3 } else { 1 }
    }
    pub(super) fn stages(self) -> (&'static [u8], &'static [u8], String) {
        let (vs, ps) = self.program.stages(self.guides);
        let state = [
            u8::from(self.hdr),
            u8::from(self.blend),
            self.samples as u8,
            self.program.slots() as u8,
        ];
        let code = super::shader_cache::CacheKey::new(&[&state, vs, ps]).hex();
        (vs, ps, code)
    }
}
// Only immutable graphics state belongs here. Attachment dimensions change
// on resize and are deliberately absent from the bounded set of variants.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct PipelineKey {
    blend: bool,
    samples: u32,
    program: Program,
    hdr: bool,
    guides: bool,
}

impl From<SurfaceKey> for PipelineKey {
    fn from(key: SurfaceKey) -> Self {
        Self {
            blend: key.blend,
            samples: key.samples,
            program: key.program,
            hdr: key.hdr,
            guides: key.guides,
        }
    }
}
#[cfg(any(feature = "dx12", feature = "vulkan"))]
mod compiler;
#[cfg(any(feature = "dx12", feature = "vulkan"))]
pub(crate) mod resident;

#[derive(Default)]
pub(crate) struct Pipelines {
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    compiler: compiler::Compiler,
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
        let key = PipelineKey::from(key);
        let mut states = self.states.borrow_mut();
        match states.entry(key) {
            std::collections::hash_map::Entry::Occupied(e) => Ok(Rc::clone(e.get())),
            std::collections::hash_map::Entry::Vacant(e) => {
                #[cfg(any(feature = "dx12", feature = "vulkan"))]
                let built = self.compiler.take(key).unwrap_or_else(build)?;
                #[cfg(feature = "metal")]
                let built = build()?;
                Ok(Rc::clone(e.insert(Rc::new(built))))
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
    /// Indirect indexed draws sharing one instance record and a page.
    pub meshlets: Option<std::ops::Range<u32>>,
    pub constants: InstanceData,
}
// 16 sampled images meet the Vulkan minimum. Slots 7 and 8 are vertex poses.
pub(crate) const BLOCK_SLOTS: usize = 7;
pub(crate) const PBR_SLOTS: u32 = 9 + BLOCK_SLOTS as u32;
pub(crate) struct Lighting {
    pub inputs: [ResourceId; 6],
    pub pages: Option<std::collections::HashMap<ResourceId, [ResourceId; BLOCK_SLOTS]>>,
}
pub(crate) struct Pass {
    pub surface: Rc<Surface>,
    /// Material table, environment, light depth, opaque refraction input,
    /// opaque camera depth and the previous transparent layer.
    pub lighting: Option<Lighting>,
    pub indirect: Option<ResourceId>,
    pub meshlet_args: Option<ResourceId>,
    /// Nonempty only for partial, single-sample shadow atlas resolves.
    /// Coordinates are [x, y, width, height] in the shared attachment.
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub regions: Vec<[u32; 4]>,
    pub draws: Vec<Draw>,
    pub target: ResourceId,
    pub guides: Option<[ResourceId; 2]>,
}

impl Pass {
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub fn needs_upload(&self) -> bool {
        self.draws.iter().any(|d| d.candidates.is_none())
    }
    pub fn targets(&self) -> impl Iterator<Item = ResourceId> {
        std::iter::once(self.target).chain(self.guides.into_iter().flatten())
    }
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub fn args_offset(&self, first: u32) -> u64 {
        self.draws
            .iter()
            .rev()
            .find_map(|d| d.candidates.as_ref())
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
            .chain(self.lighting.iter().flat_map(|l| l.inputs))
            .chain(
                self.lighting
                    .as_ref()
                    .map(|_| run.draws[0].stream.unwrap_or(run.texture)),
            )
            .chain(self.lighting.as_ref().map(|_| {
                run.draws[0]
                    .prior
                    .or(run.draws[0].stream)
                    .unwrap_or(run.texture)
            }))
            .chain(
                self.lighting
                    .as_ref()
                    .and_then(|l| l.pages.as_ref())
                    .map(|pages| pages[&run.texture])
                    .into_iter()
                    .flatten(),
            )
    }

    pub(crate) const fn slots(&self) -> u32 {
        match &self.lighting {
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
                        && a.candidates.as_ref().map(|r| r.start / WINDOW as u32)
                            == b.candidates.as_ref().map(|r| r.start / WINDOW as u32)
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
    /// Projection planes start on aligned windows even when the previous
    /// plane ended early. Never infer that gap from the live draw count.
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub fn first_slot(&self, linear: u32) -> u32 {
        self.draws[0]
            .candidates
            .as_ref()
            .map_or(linear, |span| span.start)
    }
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub const fn driven(&self) -> bool {
        self.draws[0].candidates.is_some()
    }
    // A change of LOD only replaces the mesh, not its image descriptor.
    pub fn meshes(&self) -> impl Iterator<Item = &'a [Draw]> {
        self.draws.chunk_by(|a, b| {
            a.meshlets.is_none()
                && b.meshlets.is_none()
                && a.candidates.is_none()
                && a.count == b.count
                && Rc::ptr_eq(&a.geometry, &b.geometry)
        })
    }
}
