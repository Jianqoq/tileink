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
            return false;
        }
        for y in t..=b {
            for x in l..=r {
                let i = y * self.size[0] as usize + x;
                let Some(&byte) = self.data.get(i / 4) else {
                    return false;
                };
                if ((byte >> (2 * (i % 4))) & 3) != expected {
                    return false;
                }
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
