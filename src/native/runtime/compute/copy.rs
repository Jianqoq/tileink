//! Ordered texture transfers share submission ownership with compute dispatches.
use super::{ComputeBatch, Resource, ResourceId};
use crate::native::runtime::Result;

#[derive(Clone, Copy, Debug)]
pub struct TextureCopy {
    pub source: ResourceId,
    pub destination: ResourceId,
    /// x, y, array layer; every texture has one mip level.
    pub source_origin: [u32; 3],
    pub destination_origin: [u32; 3],
    pub extent: [u32; 3],
}

#[derive(Clone, Debug)]
pub enum Command {
    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    BuildScene(ResourceId, Option<ResourceId>, Vec<ResourceId>),
    Reconstruct,
    Dispatch(usize),
    CopyTexture(TextureCopy),
}

impl ComputeBatch {
    pub(crate) fn reconstruct(&mut self, pass: super::super::reconstruction::Pass) -> Result<()> {
        if self.reconstruction.is_some() {
            return Err("only one external reconstruction per command buffer".into());
        }
        if pass.images.len() != pass.session.image_count() {
            return Err("invalid reconstruction image count".into());
        }
        for (i, id) in pass.images.iter().enumerate() {
            self.size(*id)?;
            let Resource::Texture(texture) = &self.resources[id.index()] else {
                return Err("reconstruction requires images".into());
            };
            let cache = pass.session.image_count() == 3;
            let format = if cache {
                crate::ShaderTextureFormat::Rgba32Float
            } else if pass.session.image_count() == super::super::reconstruction::RR_FORMATS.len() {
                super::super::reconstruction::RR_FORMATS[i]
            } else if i == 1 && pass.session.nrd() {
                crate::ShaderTextureFormat::Rgb10a2Unorm
            } else {
                crate::ShaderTextureFormat::Rgba16Float
            };
            let extent = if cache {
                let [w, h] = pass.session.size;
                [w, h * [4, 7, 1][i]]
            } else if i + 1 == pass.images.len() {
                pass.session.output
            } else {
                pass.session.size
            };
            if texture.size != extent || texture.layers != 1 || texture.format != format {
                return Err("invalid reconstruction guide format or extent".into());
            }
        }
        self.reconstruction = Some(pass);
        self.commands.push(Command::Reconstruct);
        Ok(())
    }
    /// Snapshot the overlapping source before writing any destination pixels.
    /// The scratch image is fully overwritten and both transfers stay on GPU.
    pub(crate) fn move_pixels(
        &mut self,
        target: ResourceId,
        region: crate::ScrollReuse,
    ) -> Result<()> {
        let scratch = self.reusable_overwritten_surface(region.extent)?;
        let extent = [region.extent[0], region.extent[1], 1];
        self.copy_texture(TextureCopy {
            source: target,
            destination: scratch,
            source_origin: [region.source[0], region.source[1], 0],
            destination_origin: [0; 3],
            extent,
        })?;
        self.copy_texture(TextureCopy {
            source: scratch,
            destination: target,
            source_origin: [0; 3],
            destination_origin: [region.destination[0], region.destination[1], 0],
            extent,
        })
    }

    /// Copies raw RGBA8 texels, without sampling or color conversion. Distinct
    /// resources are required; self-copy would have incompatible API states.
    pub fn copy_texture(&mut self, copy: TextureCopy) -> Result<()> {
        if copy.source == copy.destination {
            return Err("native texture copy requires distinct resources".into());
        }
        for (id, origin) in [
            (copy.source, copy.source_origin),
            (copy.destination, copy.destination_origin),
        ] {
            self.size(id)?;
            let Resource::Texture(texture) = &self.resources[id.index()] else {
                return Err("native texture copy requires image resources".into());
            };
            for ((offset, count), capacity) in origin.into_iter().zip(copy.extent).zip([
                texture.size[0],
                texture.size[1],
                texture.layers,
            ]) {
                if offset.checked_add(count).is_none_or(|end| end > capacity) {
                    return Err("native texture copy region exceeds image".into());
                }
            }
        }
        let (Resource::Texture(source), Resource::Texture(destination)) = (
            &self.resources[copy.source.index()],
            &self.resources[copy.destination.index()],
        ) else {
            unreachable!()
        };
        if source.format != destination.format {
            return Err("native texture copy format mismatch".into());
        }
        if !copy.extent.contains(&0) {
            self.commands.push(Command::CopyTexture(copy));
        }
        Ok(())
    }

    pub fn commands(&self) -> &[Command] {
        &self.commands
    }
}

#[cfg(test)]
#[path = "../tests/texture_copy.rs"]
mod tests;
