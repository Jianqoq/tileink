//! A graphics pass owns raw GPU leases through the existing queue receipt.
//! No scene objects or device-owning wrappers enter the retirement list.
use super::compute::ResourceId;
#[cfg(feature = "dx12")]
pub(crate) use super::dx12::graphics::{Geometry, Surface};
#[cfg(feature = "metal")]
pub(crate) use super::metal::graphics::{Geometry, Surface};
#[cfg(feature = "vulkan")]
pub(crate) use super::vulkan::graphics::{Geometry, Surface};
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

pub(crate) struct Draw {
    pub geometry: Rc<Geometry>,
    pub count: u32,
    pub texture: ResourceId,
    pub constants: [[f32; 4]; 8],
}
pub(crate) struct Pass {
    pub surface: Rc<Surface>,
    /// Material table, environment, light depth, opaque refraction input,
    /// opaque camera depth and the previous transparent layer.
    pub lighting: Option<[ResourceId; 6]>,
    pub draws: Vec<Draw>,
    pub target: ResourceId,
}

impl Pass {
    pub(crate) fn textures(&self, first: ResourceId) -> impl Iterator<Item = ResourceId> {
        std::iter::once(first).chain(self.lighting.into_iter().flatten())
    }

    pub(crate) const fn slots(&self) -> u32 {
        if self.lighting.is_some() { 7 } else { 1 }
    }

    // Keep submission order (including equal-depth ties) while binding the
    // same vertex, index and sampled resources only once per contiguous run.
    pub(crate) fn runs(&self) -> impl Iterator<Item = TextureRun<'_>> {
        self.draws
            .chunk_by(|a, b| a.texture == b.texture)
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
