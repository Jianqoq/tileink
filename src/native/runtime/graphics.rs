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

/// Data attachments store independent channels (including metallic in A).
/// They require replacement, even though their storage is also RGBA8.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct SurfaceKey {
    pub size: [u32; 2],
    pub blend: bool,
    pub samples: u32,
    pub pbr: bool,
    pub hdr: bool,
}

// Only immutable graphics state belongs here. Attachment dimensions change
// on resize and are deliberately absent from the bounded set of variants.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct PipelineKey {
    blend: bool,
    samples: u32,
    pbr: bool,
    hdr: bool,
}

#[derive(Default)]
pub(crate) struct Pipelines {
    states: std::cell::RefCell<std::collections::HashMap<PipelineKey, Rc<Pipeline>>>,
    #[cfg(feature = "metal")]
    pub(crate) libraries:
        [std::cell::OnceCell<super::metal::Object<dyn objc2_metal::MTLLibrary>>; 2],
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
            pbr: key.pbr,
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

pub(crate) struct Draw {
    pub geometry: Rc<Geometry>,
    pub count: u32,
    pub stream: Option<ResourceId>,
    pub prior: Option<ResourceId>,
    pub texture: ResourceId,
    pub bounds: [[f32; 3]; 2],
    pub constants: [[f32; 4]; 8],
}
pub(crate) struct Pass {
    pub surface: Rc<Surface>,
    /// Material table, environment, light depth, opaque refraction input,
    /// opaque camera depth and the previous transparent layer.
    pub lighting: Option<[ResourceId; 6]>,
    pub indirect: Option<ResourceId>,
    pub draws: Vec<Draw>,
    pub target: ResourceId,
}

impl Pass {
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    pub fn args_offset(&self, first: u32) -> u64 {
        self.draws.len().next_multiple_of(128) as u64 * 128 + u64::from(first) * 20
    }
    /// Index each batch in a 16 KiB window (the portable Vulkan uniform
    /// range). The last block has padding so every descriptor stays in bounds.
    pub(crate) fn instances(&self) -> super::Result<Vec<[[f32; 4]; 8]>> {
        if self.draws.len() > u32::MAX as usize / 128 {
            return Err("instance stream exceeds buffer view".into());
        }
        let mut data: Vec<_> = self.draws.iter().map(|d| d.constants).collect();
        data.resize(data.len().next_multiple_of(128), [[0.; 4]; 8]);
        Ok(data)
    }
    pub(crate) fn textures(&self, run: &TextureRun<'_>) -> impl Iterator<Item = ResourceId> {
        std::iter::once(run.texture)
            .chain(self.lighting.into_iter().flatten())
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
    }

    pub(crate) const fn slots(&self) -> u32 {
        if self.lighting.is_some() { 9 } else { 1 }
    }

    // Keep submission order (including equal-depth ties) while binding the
    // same vertex, index and sampled resources only once per contiguous run.
    pub(crate) fn runs(&self) -> impl Iterator<Item = TextureRun<'_>> {
        self.draws
            .chunks(128)
            .flat_map(|chunk| {
                chunk.chunk_by(|a, b| {
                    a.texture == b.texture && a.stream == b.stream && a.prior == b.prior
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
        self.draws
            .chunk_by(|a, b| a.count == b.count && Rc::ptr_eq(&a.geometry, &b.geometry))
    }
}
