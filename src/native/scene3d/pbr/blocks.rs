//! Native compressed material pages use raw channel views. Color transfer
//! is selected by material slot, including when one image is used twice.
use super::NativeContext;

/// Discriminants match the linear Vulkan/KTX2 format numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum BlockFormat {
    Bc1Rgb = 131,
    Bc1Rgba = 133,
    Bc2 = 135,
    Bc3 = 137,
    Bc4 = 139,
    Bc4Signed = 140,
    Bc5 = 141,
    Bc5Signed = 142,
    Bc6h = 143,
    Bc6hSigned = 144,
    Bc7 = 145,
    Etc2Rgb = 147,
    Etc2RgbA1 = 149,
    Etc2Rgba = 151,
    EacR = 153,
    EacRSigned = 154,
    EacRg = 155,
    EacRgSigned = 156,
    Astc4x4 = 157,
    Astc5x4 = 159,
    Astc5x5 = 161,
    Astc6x5 = 163,
    Astc6x6 = 165,
    Astc8x5 = 167,
    Astc8x6 = 169,
    Astc8x8 = 171,
    Astc10x5 = 173,
    Astc10x6 = 175,
    Astc10x8 = 177,
    Astc10x10 = 179,
    Astc12x10 = 181,
    Astc12x12 = 183,
}
impl BlockFormat {
    /// Accept both transfer variants. The shader decodes color before filtering.
    #[must_use]
    pub const fn from_ktx(value: u32) -> Option<Self> {
        match value {
            131 | 132 => Some(Self::Bc1Rgb),
            133 | 134 => Some(Self::Bc1Rgba),
            135 | 136 => Some(Self::Bc2),
            137 | 138 => Some(Self::Bc3),
            139 => Some(Self::Bc4),
            140 => Some(Self::Bc4Signed),
            141 => Some(Self::Bc5),
            142 => Some(Self::Bc5Signed),
            143 => Some(Self::Bc6h),
            144 => Some(Self::Bc6hSigned),
            145 | 146 => Some(Self::Bc7),
            147 | 148 => Some(Self::Etc2Rgb),
            149 | 150 => Some(Self::Etc2RgbA1),
            151 | 152 => Some(Self::Etc2Rgba),
            153 => Some(Self::EacR),
            154 => Some(Self::EacRSigned),
            155 => Some(Self::EacRg),
            156 => Some(Self::EacRgSigned),
            157 | 158 => Some(Self::Astc4x4),
            159 | 160 => Some(Self::Astc5x4),
            161 | 162 => Some(Self::Astc5x5),
            163 | 164 => Some(Self::Astc6x5),
            165 | 166 => Some(Self::Astc6x6),
            167 | 168 => Some(Self::Astc8x5),
            169 | 170 => Some(Self::Astc8x6),
            171 | 172 => Some(Self::Astc8x8),
            173 | 174 => Some(Self::Astc10x5),
            175 | 176 => Some(Self::Astc10x6),
            177 | 178 => Some(Self::Astc10x8),
            179 | 180 => Some(Self::Astc10x10),
            181 | 182 => Some(Self::Astc12x10),
            183 | 184 => Some(Self::Astc12x12),
            _ => None,
        }
    }
    #[must_use]
    pub const fn footprint(self) -> [u32; 2] {
        match self {
            Self::Astc5x4 => [5, 4],
            Self::Astc5x5 => [5, 5],
            Self::Astc6x5 => [6, 5],
            Self::Astc6x6 => [6, 6],
            Self::Astc8x5 => [8, 5],
            Self::Astc8x6 => [8, 6],
            Self::Astc8x8 => [8, 8],
            Self::Astc10x5 => [10, 5],
            Self::Astc10x6 => [10, 6],
            Self::Astc10x8 => [10, 8],
            Self::Astc10x10 => [10, 10],
            Self::Astc12x10 => [12, 10],
            Self::Astc12x12 => [12, 12],
            _ => [4, 4],
        }
    }
    #[must_use]
    pub const fn bytes(self) -> usize {
        match self {
            Self::Bc1Rgb
            | Self::Bc1Rgba
            | Self::Bc4
            | Self::Bc4Signed
            | Self::Etc2Rgb
            | Self::Etc2RgbA1
            | Self::EacR
            | Self::EacRSigned => 8,
            _ => 16,
        }
    }
    #[must_use]
    pub fn level_bytes(self, [w, h]: [u32; 2]) -> Option<usize> {
        let [x, y] = self.footprint();
        (w.div_ceil(x) as usize)
            .checked_mul(h.div_ceil(y) as usize)?
            .checked_mul(self.bytes())
    }
    /// Sampled 2D blocks must support both transfer and shader reads.
    #[must_use]
    pub fn supported(self, ctx: &NativeContext) -> bool {
        ctx.adapter.supports_blocks(self)
    }
}
