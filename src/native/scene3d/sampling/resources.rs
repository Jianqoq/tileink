//! Explicit device ownership. Clones share the immutable mask. No global device
//! registry and no texture allocation for the arithmetic sequences.
use super::{Sequence, sequence::MASK};
use crate::{NativeContext, NativeError, NativeTexture};
use std::{cell::OnceCell, rc::Rc};

#[derive(Clone)]
pub struct SamplingDevice {
    blue: Rc<OnceCell<NativeTexture>>,
    pub(super) geometry: Rc<std::cell::RefCell<super::scene::Library>>,
    // Release all cached device objects before the final logical device owner.
    pub(in crate::native::scene3d) context: NativeContext,
}

impl SamplingDevice {
    #[must_use]
    pub fn new(context: &NativeContext) -> Self {
        Self {
            context: context.clone(),
            blue: Rc::default(),
            geometry: Rc::default(),
        }
    }
    /// Bind this image only for STBN. The first upload uses the same queue
    /// as consumers, so it needs no CPU fence wait.
    /// # Errors
    /// Device allocation or upload failed. A failed upload can be retried.
    pub fn blue_noise(&self) -> Result<&NativeTexture, NativeError> {
        if let Some(mask) = self.blue.get() {
            return Ok(mask);
        }
        let image = self.context.create_texture(32, 1024)?;
        let bytes = MASK
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|&[r, g, b]| [r, g, b, 255])
            .collect();
        let _upload = image.upload_rgba8(bytes)?;
        Ok(self.blue.get_or_init(|| image))
    }

    /// Logical immutable texture bytes, excluding driver padding.
    #[must_use]
    pub fn table_bytes(&self) -> usize {
        if self.blue.get().is_some() {
            32 * 1024 * 4
        } else {
            0
        }
    }
}

macro_rules! source {
    ($file:literal) => {
        include_str!(concat!("../../../shaders/sampling/", $file))
    };
}
pub(super) use source;

impl Sequence {
    /// Shared shader library for use in a native kernel. Metal callers supply
    /// the usual `metal_stdlib` preamble. STBN requires a read-only 2D mask.
    #[must_use]
    pub fn shader_library(self) -> String {
        super::Sequences::uniform(self).shader_library()
    }
}
impl super::Sequences {
    pub(super) fn algorithm_mask(self) -> u32 {
        Sequence::ALL
            .into_iter()
            .filter(|&s| self.uses(s))
            .fold(0, |m, s| m | (1 << s as u32))
    }
    /// Compile once per set of active sequences. Changing the domain
    /// assignment alone only changes the packed routing uniform.
    #[must_use]
    pub fn shader_library(self) -> String {
        let mask = self.algorithm_mask();
        let mut text = format!("#define TI_ALGORITHMS {mask}\n");
        text.push_str(source!("common.hlsli"));
        if self.uses(Sequence::OwenSobol) || self.uses(Sequence::ZPlusPlus) {
            text.push_str(source!("sequence/owen.hlsli"));
        }
        if self.uses(Sequence::OwenSobol) {
            text.push_str(source!("sequence/sobol.hlsli"));
        }
        if self.uses(Sequence::Stbn) {
            text.push_str(source!("sequence/stbn.hlsli"));
        }
        if self.uses(Sequence::ZPlusPlus) {
            text.push_str(source!("sequence/zpp.hlsli"));
        }
        text.push_str(source!("sequence.hlsli"));
        text
    }
}
