//! Pack complete mip levels linearly in block units. Each page has one
//! hardware format. Shader addresses never filter into a neighbouring image.
use super::{
    BlockFormat, ComputeBatch, NativeContext, NativeError, NativeTexture, atlas::Image, graphics,
    invalid,
};

pub(super) struct Page {
    pub format: BlockFormat,
    bytes: Vec<u8>,
    pitch: u32,
    blocks: u32,
}
impl Page {
    pub fn reserve(
        pages: &mut Vec<Self>,
        ctx: &NativeContext,
        format: BlockFormat,
        levels: &[Vec<u8>],
    ) -> Result<(), NativeError> {
        let i = if let Some(i) = pages.iter().position(|p| p.format == format) {
            i
        } else {
            if !format.supported(ctx) || pages.len() >= graphics::BLOCK_SLOTS {
                return Err(invalid(
                    "unsupported compressed page or too many page formats",
                ));
            }
            pages.push(Self {
                format,
                bytes: Vec::new(),
                pitch: 0,
                blocks: 0,
            });
            pages.len() - 1
        };
        let page = &mut pages[i];
        let limit = ctx.capabilities().max_texture_dimension.min(16384);
        let [bw, bh] = format.footprint();
        let blocks = levels
            .iter()
            .map(|v| v.len() / format.bytes())
            .sum::<usize>();
        let total = page.blocks as usize + blocks;
        if total > (limit / bw) as usize * (limit / bh) as usize {
            return Err(invalid("compressed material page too large"));
        }
        page.blocks = total as u32;
        Ok(())
    }
    pub fn prepare(&mut self, limit: u32) {
        let blocks = self.blocks;
        self.pitch = blocks.min(limit.min(16384) / self.format.footprint()[0]);

        self.bytes.reserve_exact(self.len());
    }
    const fn rows(&self) -> u32 {
        self.blocks.div_ceil(self.pitch)
    }
    const fn len(&self) -> usize {
        (self.pitch * self.rows()) as usize * self.format.bytes()
    }
    pub fn append(
        pages: &mut [Self],
        format: BlockFormat,
        levels: &[Vec<u8>],
        [w, h]: [u32; 2],
    ) -> Result<Image, NativeError> {
        let (slot, page) = pages
            .iter_mut()
            .enumerate()
            .find(|(_, p)| p.format == format)
            .ok_or_else(|| invalid("missing compressed page"))?;
        let start = page.bytes.len() / format.bytes();
        for bytes in levels {
            page.bytes.extend_from_slice(bytes);
        }
        let [bw, bh] = format.footprint();
        // The first invalid 2D atlas X is the compressed page discriminator.
        // BC1 RGB has opaque black where BC1 RGBA has transparent black.
        let opaque = if format == BlockFormat::Bc1Rgb { 8 } else { 0 };
        Ok(Image {
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            alpha_bounds: None,
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            block_bounds: None,
            #[cfg(any(feature = "dx12", feature = "vulkan"))]
            point_coverage: None,
            base: [16384 + slot as u32 + opaque, start as u32, w, h],
            mips: [bw, bh, page.pitch, levels.len() as u32 - 1],
        })
    }
    pub fn upload(
        mut self,
        ctx: &NativeContext,
        batch: &mut ComputeBatch,
    ) -> Result<NativeTexture, NativeError> {
        let [bw, bh] = self.format.footprint();
        let image = ctx.allocate_image(
            [self.pitch * bw, self.rows() * bh],
            1,
            false,
            crate::ShaderTextureFormat::Rgba8Unorm,
            Some(self.format),
        )?;
        self.bytes.resize(self.len(), 0);
        batch
            .add_upload(&image, self.bytes)
            .map_err(NativeError::Recording)?;
        Ok(image)
    }
}
