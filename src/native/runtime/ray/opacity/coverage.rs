//! Immutable mip-zero coverage inside an otherwise mutable RGBA atlas.
//! Two bits per texel. Unknown includes padding, animation and partial
//! alpha. No GPU readback and no inference from the first animation frame.
use std::rc::Rc;

pub(in crate::native) struct Coverage {
    size: [u32; 2],
    rows: u32,
    data: Box<[u8]>,
}

impl Coverage {
    pub(in crate::native) fn rgba(size: [u32; 2], rgba: &[u8]) -> Option<Rc<Self>> {
        if !rgba.as_chunks::<4>().0.iter().any(|texel| texel[3] == 0) {
            return None;
        }
        let mut bits = vec![0; rgba.len().div_ceil(16)];
        for (i, texel) in rgba.as_chunks::<4>().0.iter().enumerate() {
            let code = match texel[3] {
                0 => 1,
                255 => 2,
                _ => 0,
            };
            bits[i / 4] |= code << ((i % 4) * 2);
        }
        Some(Rc::new(Self {
            size,
            rows: size[1],
            data: bits.into(),
        }))
    }
    pub(in crate::native) fn masked(size: [u32; 2], rows: u32, bytes: &[u8]) -> Option<Rc<Self>> {
        // Reject an all-unknown or all-solid page. State 11 is reserved
        // and, like 00, never authorizes a hardware coverage decision.
        let any_hole = bytes.iter().any(|b| b & !(b >> 1) & 0x55 != 0);
        any_hole.then(|| {
            Rc::new(Self {
                size,
                rows,
                data: bytes.into(),
            })
        })
    }
    pub(super) const fn size(&self) -> [u32; 2] {
        self.size
    }
    pub(super) fn all(&self, lo: [i32; 2], hi: [i32; 2], expected: u8) -> bool {
        self.uniform(lo, hi) == expected
    }
    // Return the common two-bit code, or unknown (00). A row spans at
    // most eight texels starting up to three texels into a byte, so a
    // single unaligned 32-bit word always covers the requested interval.
    pub(super) fn uniform(&self, lo: [i32; 2], hi: [i32; 2]) -> u8 {
        let wrap = |v: [i32; 2]| {
            [
                v[0].clamp(0, self.size[0] as i32 - 1) as usize,
                v[1].clamp(0, self.size[1] as i32 - 1) as usize,
            ]
        };
        let [l, t] = wrap(lo);
        let [r, b] = wrap(hi);
        // A large UV footprint is left to the ordinary coverage query.
        if b >= self.rows as usize || r - l >= 8 || b - t >= 8 {
            return 0;
        }
        let first = t * self.size[0] as usize + l;
        let Some(&head) = self.data.get(first / 4) else {
            return 0;
        };
        let expected = (head >> (2 * (first % 4))) & 3;
        if expected != 1 && expected != 2 {
            return 0;
        }
        if l == r && t == b {
            return expected;
        }
        let mask = (1u32 << (2 * (r - l + 1))) - 1;
        let target = u32::from(expected) * 0x5555_5555;
        for y in t..=b {
            let i = y * self.size[0] as usize + l;
            let Some(bytes) = self.data.get(i / 4..) else {
                return 0;
            };
            let word = if let Some(bytes) = bytes.first_chunk::<4>() {
                u32::from_le_bytes(*bytes)
            } else {
                let mut tail = [0; 4];
                tail[..bytes.len()].copy_from_slice(bytes);
                u32::from_le_bytes(tail)
            };
            if ((word >> (2 * (i % 4))) ^ target) & mask != 0 {
                return 0;
            }
        }
        expected
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cutout_coverage_matches_individual_texels_on_unaligned_rows() {
        let codes: Vec<_> = (0..17 * 9)
            .map(|i| match (i + 3 * (i / 17)) % 24 {
                0..=8 => 1_u8,
                9..=18 => 2,
                19 => 0,
                _ => 3,
            })
            .collect();
        let mut bits = vec![0; codes.len().div_ceil(4)];
        for (i, code) in codes.iter().enumerate() {
            bits[i / 4] |= code << (2 * (i % 4));
        }
        let image = Coverage::masked([17, 9], 9, &bits).unwrap();
        for y in 0..9 {
            for x in 0..17 {
                for t in y..(y + 8).min(9) {
                    for r in x..(x + 8).min(17) {
                        for expected in [1, 2] {
                            let all = (y..=t).all(|row| {
                                (x..=r).all(|col| codes[(row * 17 + col) as usize] == expected)
                            });
                            assert_eq!(image.all([x, y], [r, t], expected), all);
                        }
                    }
                }
            }
        }
        let short = Coverage::masked([17, 9], 9, &bits[..3]).unwrap();
        assert!(!short.all([16, 8], [16, 8], 1));
        assert!(!image.all([0, 0], [8, 0], 1));
    }

    #[test]
    fn cutout_coverage_preserves_unknown_and_clamps_to_logical_image() {
        let a = Coverage::masked([4, 2], 1, &[0b1100_1001]).unwrap();
        assert!(a.all([-50, -10], [0, 0], 1));
        assert!(a.all([1, 0], [1, 0], 2));
        assert!(!a.all([0, 0], [1, 0], 1));
        for x in [2, 3, 12] {
            assert!(!a.all([x, 0], [x, 0], 1));
            assert!(!a.all([x, 0], [x, 0], 2));
        }
        assert!(!a.all([0, 0], [0, 1], 1));
        assert!(Coverage::masked([4, 2], 2, &[0, 0xaa]).is_none());
        let rgba = Coverage::rgba([3, 1], &[0, 0, 0, 0, 0, 0, 0, 127, 0, 0, 0, 255]).unwrap();
        assert!(rgba.all([-1, 0], [0, 0], 1));
        assert!(!rgba.all([0, 0], [1, 0], 1));
        assert!(rgba.all([2, 0], [9, 0], 2));
    }
}
