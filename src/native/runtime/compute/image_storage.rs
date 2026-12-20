#[cfg(feature = "metal")]
use super::TextureCopy;
use super::{ComputeBatch, Resource, ResourceId};

use crate::native::{NativeTexture, runtime::Result};

impl ComputeBatch {
    /// Seed a persistent material asset through the same row-padded staging
    /// path as cached images. A full upload needs no prior initialization.
    pub(in crate::native) fn with_texture_upload(
        texture: &NativeTexture,
        bytes: Vec<u8>,
    ) -> Result<Self> {
        let mut batch = Self::new();
        batch.add_upload(texture, bytes)?;
        Ok(batch)
    }

    /// Batch all material pages into one submission and one lifetime.
    pub(in crate::native) fn add_upload(
        &mut self,
        texture: &NativeTexture,
        bytes: impl Into<super::resource::TextureBytes>,
    ) -> Result<()> {
        let bytes = bytes.into();
        if texture.array || self.imports.contains_key(&texture.allocation_id()) {
            return Err("expected a unique 2D asset upload".into());
        }
        let expected = match texture.state.blocks {
            Some(f) => f.level_bytes(texture.size),
            None => (texture.size[0] as usize)
                .checked_mul(texture.size[1] as usize)
                .and_then(|n| n.checked_mul(texture.format.bytes_per_pixel())),
        };
        if expected != Some(bytes.len()) {
            return Err("invalid asset upload byte count".into());
        }
        let id = self.import_texture_inner(texture, false)?;
        let Resource::Texture(input) = &mut self.resources[id.index] else {
            unreachable!()
        };
        input.bytes = bytes;
        Ok(())
    }

    /// Transfer a fully initialized image to the renderer's immutable image cache.
    /// Its source stage may write before this call; later commands may only read it.
    /// Windows uploads directly into a pooled lease, removing the duplicate atlas
    /// allocation/copy at its source. GPU-rendered images already own a native lease;
    /// clone that owner instead of allocating and copying another complete image.
    pub(crate) fn retain_image(&mut self, source: ResourceId) -> Result<NativeTexture> {
        self.size(source)?;
        let Resource::Texture(input) = &self.resources()[source.index()] else {
            return Err("native image snapshot requires a texture".into());
        };
        if let Some(texture) = &input.persistent {
            return Ok(texture.clone());
        }
        let (size, layers, array) = (input.size, input.layers, input.array);
        #[cfg(any(feature = "dx12", feature = "vulkan"))]
        {
            if input.bytes.is_empty() {
                return Err("image retention requires initialized batch-owned storage".into());
            }
            let texture = self
                .surface_pool
                .as_ref()
                .ok_or("image retention needs a renderer context")?
                .borrow_mut()
                .acquire_image(size, layers, array)?;
            let Resource::Texture(input) = &mut self.resources[source.index()] else {
                unreachable!("validated image resource")
            };
            input.persistent = Some(texture.clone());
            // An atlas promoted in place already has a full staging upload.
            // A later table binding must resolve to that exact resource.
            self.imports.insert(texture.allocation_id(), source);
            Ok(texture)
        }
        #[cfg(feature = "metal")]
        {
            let texture = self.context()?.create_texture_kind(size, layers, array)?;
            // This private import never exposes an undefined array for sampling: its
            // next command covers every layer. Acceptance alone publishes initialization.
            let destination = self.import_texture_inner(&texture, false)?;
            self.copy_texture(TextureCopy {
                source,
                destination,
                source_origin: [0; 3],
                destination_origin: [0; 3],
                extent: [size[0], size[1], layers],
            })?;
            Ok(texture)
        }
    }
}
