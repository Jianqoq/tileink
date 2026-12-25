//! Conservative alpha bounds over immutable BC7 mip-zero blocks. No texel
//! readback or decompressed copy. All BC7 interpolation is convex within a
//! subset, so the expanded alpha endpoints bound every texel.
//! <https://learn.microsoft.com/windows/win32/direct3d11/bc7-format-mode-reference>

use std::{cell::OnceCell, rc::Rc};

fn interval(block: &[u8; 16]) -> (u8, u8) {
    let mode = block[0].trailing_zeros();
    let bits = u128::from_le_bytes(*block);
    // Include both edges of the endpoint quantization interval. This
    // includes either P-bit value and any replicated low bits.
    let pair = |offset: u32, width: u32| {
        let mask = (1u8 << (8 - width)) - 1;
        let endpoint = |i| ((bits >> i) as u8) << (8 - width);
        let (a, b) = (endpoint(offset), endpoint(offset + width));
        (a.min(b), a.max(b) | mask)
    };
    match mode {
        4 | 5 => {
            // The stored scalar can have been swapped with R, G or B.
            let rotation = (block[0] >> (mode + 1)) & 3;
            let color = if mode == 4 { 5 } else { 7 };
            if rotation == 0 {
                pair(8 + 6 * color, color + 1)
            } else {
                pair(8 + 2 * color * u32::from(rotation - 1), color)
            }
        }
        6 => pair(49, 7),
        7 => {
            let (a, b) = pair(74, 5);
            let (c, d) = pair(84, 5);
            (a.min(c), b.max(d))
        }
        0..=3 => (255, 255),
        _ => (0, 255), // Reserved encoding: never make a hardware decision.
    }
}

pub(in crate::native) struct Bounds {
    size: [u32; 2],
    lowest: u8,
    base: Box<[u8]>,
    minimum: Box<[u8]>,
    coarser: OnceCell<Vec<Box<[u8]>>>,
}

impl Bounds {
    pub(in crate::native) fn new(size: [u32; 2], bytes: &[u8]) -> Option<Rc<Self>> {
        if !size.iter().all(|&d| d >= 4 && d.is_power_of_two())
            || bytes.len() != size[0] as usize * size[1] as usize
        {
            return None;
        }
        let (minimum, base): (Vec<_>, Vec<_>) =
            bytes.as_chunks::<16>().0.iter().map(interval).unzip();
        let lowest = *base.iter().min()?;
        (lowest < u8::MAX).then(|| {
            Rc::new(Self {
                size,
                lowest,
                base: base.into(),
                minimum: minimum.into(),
                coarser: OnceCell::new(),
            })
        })
    }
    pub(super) const fn size(&self) -> [u32; 2] {
        self.size
    }
    pub(super) const fn lowest(&self) -> u8 {
        self.lowest
    }

    // Most atlas images never participate in a cutout test. Generate the
    // reduction chain only for those actually bound to eligible geometry.
    fn reduce(&self) -> Vec<Box<[u8]>> {
        let [mut w, mut h] = self.size.map(|d| d as usize / 4);
        let mut levels: Vec<Box<[u8]>> = Vec::new();
        while w > 1 && h > 1 {
            let src = levels.last().unwrap_or(&self.base);
            let mut dst = Vec::with_capacity(w * h / 4);
            for rows in src.chunks_exact(w * 2) {
                let (a, b) = rows.split_at(w);
                for x in (0..w).step_by(2) {
                    dst.push(a[x].max(a[x + 1]).max(b[x]).max(b[x + 1]));
                }
            }
            levels.push(dst.into_boxed_slice());
            w /= 2;
            h /= 2;
        }
        levels
    }

    // Use a bounded scan for both cutout decisions. Increasing the
    // footprint beyond the scan limit can only produce an unknown state.
    fn all_blocks(&self, lo: [i32; 2], hi: [i32; 2], matches: impl Fn(usize) -> bool) -> bool {
        let [w, h] = self.size.map(|d| d as usize / 4);
        for y in (lo[1] >> 2)..=(hi[1] >> 2) {
            let row = (y as usize & (h - 1)) * w;
            for x in (lo[0] >> 2)..=(hi[0] >> 2) {
                if !matches(row + (x as usize & (w - 1))) {
                    return false;
                }
            }
        }
        true
    }
    pub(super) fn opaque(&self, lo: [i32; 2], hi: [i32; 2], threshold: u8) -> bool {
        (hi[0] - lo[0]).max(hi[1] - lo[1]) <= 64
            && self.all_blocks(lo, hi, |i| self.minimum[i] >= threshold)
    }

    /// Inclusive bounds in unwrapped texel coordinates. For small footprints
    /// visit only the intersected BC7 blocks. A coarser cell may also contain
    /// opaque texels outside the filter footprint.
    pub(super) fn transparent(&self, lo: [i32; 2], hi: [i32; 2], limit: u8) -> bool {
        let span = (hi[0] - lo[0]).max(hi[1] - lo[1]) as u32;
        // Bound the exact scan to at most 9 x 9 blocks including partial
        // blocks at the ends. Keep the constant-time lookup for large spans.
        if span > 4 && span <= 32 {
            return self.all_blocks(lo, hi, |i| self.base[i] <= limit);
        }
        let shift = span.max(4).next_power_of_two().ilog2();
        let grid = if shift == 2 {
            &self.base
        } else if let Some(level) = self
            .coarser
            .get_or_init(|| self.reduce())
            .get(shift as usize - 3)
        {
            level
        } else {
            return false;
        };
        let [w, h] = self.size.map(|d| (d >> shift) as usize);
        let x = |v: i32| (v >> shift) as usize & (w - 1);
        let y = |v: i32| ((v >> shift) as usize & (h - 1)) * w;
        let (l, r, t, b) = (x(lo[0]), x(hi[0]), y(lo[1]), y(hi[1]));
        grid[t + l]
            .max(grid[t + r])
            .max(grid[b + l])
            .max(grid[b + r])
            <= limit
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cutout_map_bounds_both_subsets_and_rotated_alpha() {
        // Opaque RGB modes and the reserved encoding must never disappear.
        for tag in [0u128, 1, 2, 4, 8] {
            assert_eq!(interval(&tag.to_le_bytes()).1, 255);
        }
        assert_eq!(interval(&[0; 16]), (0, 255));
        assert_eq!(interval(&[1; 16]), (255, 255));
        for (mode, width) in [(4u32, 5u32), (5, 7)] {
            for rotation in 0..=3u32 {
                let header = (1u128 << mode) | (u128::from(rotation) << (mode + 1));
                let (offset, bits) = if rotation == 0 {
                    (8 + 6 * width, width + 1)
                } else {
                    (8 + 2 * width * (rotation - 1), width)
                };
                assert!(interval(&header.to_le_bytes()).1 < 8);
                for endpoint in 0..=1 {
                    let block = header | (((1u128 << bits) - 1) << (offset + endpoint * bits));
                    assert_eq!(interval(&block.to_le_bytes()), (0, 255));
                }
            }
        }
        for (mode, offset, count, bits) in [(6, 49, 2, 7), (7, 74, 4, 5)] {
            for i in 0..count {
                let block = (1u128 << mode) | (((1u128 << bits) - 1) << (offset + bits * i));
                assert_eq!(interval(&block.to_le_bytes()), (0, 255));
            }
        }
    }
    #[test]
    fn cutout_map_never_skips_an_interior_or_wrapped_texel() {
        let mut bytes = 64u128.to_le_bytes().repeat(8 * 4);
        bytes[16 * (8 + 2)] = 1; // opaque at [8..12,4..8]
        let bounds = Bounds::new([32, 16], &bytes).unwrap();
        assert!(bounds.opaque([8, 4], [11, 7], 255));
        assert!(bounds.opaque([-24, -12], [-21, -9], 255));
        assert!(!bounds.opaque([8, 4], [12, 7], 128));
        assert!(!bounds.opaque([8, 4], [40, 7], 128));
        // The footprint starts just beyond the opaque block in the same
        // reduction cell. Wrapping must give the same answer.
        assert!(bounds.transparent([12, 4], [18, 6], 127));
        assert!(bounds.transparent([-20, -12], [-14, -10], 127));
        assert!(!bounds.transparent([-21, -12], [-14, -10], 127));
        assert!(!bounds.transparent([0, 0], [15, 12], 127));
        assert!(!bounds.transparent([-24, -12], [-23, -11], 127));
        assert!(!bounds.transparent([39, 19], [40, 20], 127));
        assert!(bounds.transparent([-2, -2], [1, 1], 127));
        assert!(!bounds.transparent([-33, 4], [80, 5], 127));
        assert!(Bounds::new([12, 4], &bytes[..48]).is_none());
    }
}
