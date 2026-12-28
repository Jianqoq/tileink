//! Skip a microtriangle only if every possible filtered alpha fails the
//! cutoff for every material using the shared mask.
use std::rc::Rc;
mod bc7;
mod coverage;
pub(in crate::native) use coverage::Coverage;
pub(in crate::native) mod charts;
pub(in crate::native) use bc7::Bounds as BlockBounds;

#[derive(Clone, PartialEq, Eq)]
pub(in crate::native) enum Cutout {
    Corners(Corners),
    Indexed(charts::Indexed),
}
impl Cutout {
    pub(in crate::native) fn bake_ordered(
        &self,
        count: u32,
        order: Option<&[u8]>,
    ) -> (Vec<u8>, Vec<u16>) {
        match self {
            Self::Corners(c) => c.bake_ordered(count, order),
            Self::Indexed(c) => {
                debug_assert!(order.is_none());
                c.bake(count)
            }
        }
    }
}

pub(in crate::native) const LEVEL: u32 = 6;
const N: usize = 1 << LEVEL;
pub(in crate::native) type Tiles = Rc<[u64; N]>;

/// Zero maxima are common in cutouts. Store intermediate maxima sparsely
/// and leave tiles containing a fully opaque texel to the shader.
pub(in crate::native) struct AlphaBounds {
    zero: [u64; N],
    partial: Box<[[u8; 3]]>,
}

/// Include both neighbours of every possible bilinear sample at level zero,
/// wrapping at seams. The image is immutable but the cutoff can change.
pub(in crate::native) fn alpha_bounds(
    [w, h]: [u32; 2],
    rgba: &[u8],
    track_partial: bool,
) -> Option<Rc<AlphaBounds>> {
    let (w, h) = (w as usize, h as usize);
    if w < N || h < N || !w.is_power_of_two() || !h.is_power_of_two() {
        return None;
    }
    let stop = if track_partial { 255 } else { 1 };
    let mut zero = [0u64; N];
    let mut partial = Vec::new();
    for (y, row) in zero.iter_mut().enumerate() {
        'tile: for x in 0..N {
            let mut max = 0;
            for j in y * h / N + h - 1..=(y + 1) * h / N + h {
                let offset = (j & (h - 1)) * w;
                for i in x * w / N + w - 1..=(x + 1) * w / N + w {
                    let alpha = rgba[4 * (offset + (i & (w - 1))) + 3];
                    if alpha >= stop {
                        continue 'tile;
                    }
                    max = max.max(alpha);
                }
            }
            if max == 0 {
                *row |= 1 << x;
            } else {
                partial.push([x as u8, y as u8, max]);
            }
        }
    }
    (!partial.is_empty() || zero.iter().any(|&r| r != 0)).then(|| {
        Rc::new(AlphaBounds {
            zero,
            partial: partial.into_boxed_slice(),
        })
    })
}

impl AlphaBounds {
    pub(in crate::native) fn zero_tiles(&self) -> Option<Tiles> {
        self.zero
            .iter()
            .any(|&r| r != 0)
            .then(|| Rc::new(self.zero))
    }
    /// Each pair is the base alpha factor and binary cutoff. Near equality,
    /// leave UNORM conversion, bilinear interpolation and rounding to the GPU.
    pub(in crate::native) fn transparent_tiles(
        &self,
        mut masks: impl Iterator<Item = [f32; 2]>,
    ) -> Option<Tiles> {
        let limit = masks.try_fold(255f32, |limit, [factor, cutoff]| {
            if cutoff <= 0. {
                return None;
            }
            let guarded = (cutoff - 16. * f32::EPSILON).max(0.);
            Some(limit.min(guarded * 255. / factor.max(f32::MIN_POSITIVE)))
        })?;
        let mut rows = self.zero;
        for &[x, y, alpha] in &self.partial {
            if f32::from(alpha) < limit {
                rows[y as usize] |= 1 << x;
            }
        }
        rows.iter().any(|&r| r != 0).then(|| Rc::new(rows))
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(in crate::native) struct Corners {
    pub tiles: Tiles,
    pub pattern: u32,
    pub faces: Option<Rc<[u8]>>,
}

// Vulkan ray traversal uses the hierarchical microtriangle order. Interleave
// edge parity and orientation bits, visiting both halves of interior cells.
// https://docs.vulkan.org/spec/latest/chapters/raytraversal.html
const fn index(u: usize, v: usize, upper: usize) -> usize {
    let even = (u ^ (u + v + upper)) & (N - 1);
    let toggles = (u ^ v) & even;
    let mut parity = toggles;
    parity ^= parity >> 1;
    parity ^= parity >> 2;
    parity ^= parity >> 4;
    let odd = ((parity ^ u) & !even) | toggles;
    let mut result = 0;
    let mut bit = 0;
    while bit < LEVEL {
        result |= ((even >> bit) & 1) << (2 * bit);
        result |= ((odd >> bit) & 1) << (2 * bit + 1);
        bit += 1;
    }
    result
}

// Inverse of index(), shared by all charts. Four consecutive entries
// are the children of one parent and occupy exactly one output byte.
static MICRO_TRIANGLES: [[u8; 3]; N * N] = {
    let mut slots = [[0; 3]; N * N];
    let mut v = 0;
    while v < N {
        let mut u = 0;
        while u + v < N {
            slots[index(u, v, 0)] = [u as u8, v as u8, 0];
            if u + v + 1 < N {
                slots[index(u, v, 1)] = [u as u8, v as u8, 1];
            }
            u += 1;
        }
        v += 1;
    }
    slots
};

// For 0/1 corner UVs each component is constant, one barycentric
// coordinate, or its complement. A microtriangle fits in one UV tile.
const fn axis(bits: u32, [w, u, v]: [usize; 3]) -> usize {
    match bits & 0b01_01_01 {
        0b00_00_01 => w,
        0b00_01_00 => u,
        0b01_00_00 => v,
        0b01_01_00 => N - 1 - w,
        0b01_00_01 => N - 1 - u,
        0b00_01_01 => N - 1 - v,
        _ => 0, // both 0 and 1 lie on the repeat seam
    }
}

pub(in crate::native) const MAP_BYTES: usize = N * N / 4;
impl Corners {
    fn write_map(&self, uv: u32, dst: &mut [u8]) {
        // Four-state encoding, 10 = unknown (shader decides), 00 = transparent.
        dst.fill(0xaa);
        for v in 0..N {
            for u in 0..N - v {
                for upper in 0..=usize::from(u + v + 1 < N) {
                    let bary = [N - 1 - u - v - upper, u, v];
                    let x = axis(uv, bary);
                    let y = axis(uv >> 1, bary);
                    if self.tiles[y] & (1 << x) != 0 {
                        let i = index(u, v, upper);
                        dst[i / 4] &= !(2 << ((i % 4) * 2));
                    }
                }
            }
        }
    }

    /// Only bake each distinct UV triangle once, irrespective of mesh
    /// or instance count. Both orders refer to the original corner order.
    #[cfg(test)]
    pub(in crate::native) fn bake(&self, count: u32) -> (Vec<u8>, Vec<u16>) {
        self.bake_ordered(count, None)
    }
    pub(in crate::native) fn bake_ordered(
        &self,
        count: u32,
        order: Option<&[u8]>,
    ) -> (Vec<u8>, Vec<u16>) {
        let mut maps = Vec::new();
        let mut table = [u16::MAX; 64];
        let mut lookup = |code: u8| {
            let id = &mut table[code as usize];
            if *id == u16::MAX {
                let offset = maps.len();
                *id = (offset / MAP_BYTES) as u16;
                maps.resize(offset + MAP_BYTES, 0);
                self.write_map(u32::from(code), &mut maps[offset..]);
            }
            *id
        };
        let indices = if let Some(faces) = &self.faces {
            let codes = order.unwrap_or(faces);
            debug_assert_eq!(codes.len(), count as usize);
            codes.iter().copied().map(lookup).collect()
        } else {
            let mut cycle = [0u16; 4];
            for (i, entry) in cycle.iter_mut().enumerate().take(count as usize) {
                *entry = lookup(((self.pattern >> (6 * i)) & 63) as u8);
            }
            match order {
                None => cycle.into_iter().cycle().take(count as usize).collect(),
                Some(faces) => faces.iter().map(|&i| cycle[i as usize]).collect(),
            }
        };
        (maps, indices)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cutout_map_indexes_nonperiodic_faces_in_source_and_cluster_order() {
        use super::super::cluster::Partition;
        let faces: Rc<[u8]> = Rc::from([6, 27, 0, 6, 63, 6, 27]);
        let labels = [9, 7, 7, 2, 9, 7, 2];
        let (partition, _) =
            Partition::create(&(0..21).collect::<Vec<_>>(), &labels, Some(&faces)).unwrap();
        let mask = Corners {
            tiles: Rc::new(std::array::from_fn(|i| (1u64 << i).wrapping_sub(1))),
            pattern: 0,
            faces: Some(faces.clone()),
        };
        let (data, ids) = mask.bake(7);
        assert_eq!(ids, [0, 1, 2, 0, 3, 0, 1]);
        assert_eq!(data.len(), 4 * MAP_BYTES);
        let (ordered, remap) = mask.bake_ordered(7, Some(&partition.uv_order));
        for (i, source) in [3, 6, 1, 2, 5, 0, 4].into_iter().enumerate() {
            let mut expected = vec![0; MAP_BYTES];
            mask.write_map(u32::from(faces[source]), &mut expected);
            assert_eq!(
                ordered
                    .chunks_exact(MAP_BYTES)
                    .nth(remap[i] as usize)
                    .unwrap(),
                expected
            );
            assert_eq!(
                data.chunks_exact(MAP_BYTES)
                    .nth(ids[source] as usize)
                    .unwrap(),
                expected
            );
        }
    }
    #[test]
    fn cutout_map_all_binary_triangles_reuse_the_same_dictionary() {
        let mask = Corners {
            tiles: Rc::new([0x3333_1111_ffff_0000; N]),
            pattern: 0,
            faces: Some((0..64).chain((0..64).rev()).collect()),
        };
        let (data, ids) = mask.bake(128);
        assert_eq!(data.len(), 64 * MAP_BYTES);
        assert_eq!(ids.len(), 128);
        for (code, raw) in data.chunks_exact(MAP_BYTES).enumerate() {
            assert_eq!(ids[code], code as u16);
            assert_eq!(ids[code], ids[127 - code]);
            let mut expected = [0; MAP_BYTES];
            mask.write_map(code as u32, &mut expected);
            assert_eq!(raw, expected);
        }
    }

    #[test]
    fn cutout_map_covers_every_microtriangle_once() {
        let mut seen = [false; N * N];
        for v in 0..N {
            for u in 0..N - v {
                for flip in 0..=usize::from(u + v + 1 < N) {
                    assert!(!std::mem::replace(&mut seen[index(u, v, flip)], true));
                }
            }
        }
        assert!(seen.iter().all(|x| *x));
        assert_eq!(
            [
                index(0, 0, 0),
                index(0, 0, 1),
                index(1, 0, 0),
                index(0, 1, 0)
            ],
            [0, 1, 2, 3]
        );
    }
    #[test]
    fn cutout_map_requires_every_material_to_reject_the_filter_footprint() {
        let mut data = vec![127; 4 * N * N];
        data[3] = 128;
        assert!(alpha_bounds([N as u32; 2], &data, false).is_none());
        let bounds = alpha_bounds([N as u32; 2], &data, true).unwrap();
        assert!(bounds.zero_tiles().is_none());
        let tiles = |masks: &[[f32; 2]]| bounds.transparent_tiles(masks.iter().copied());
        // One high texel protects both sides of the repeat seam.
        let half = tiles(&[[1., 0.5]]).unwrap();
        assert_ne!(half[2] & (1 << 2), 0);
        assert_eq!(half[N - 1] >> (N - 1), 0);
        assert_eq!(half[1] & 1, 0);
        // Equality passes the GPU test. A less restrictive material sharing
        // the same image must therefore keep the entire footprint visible.
        assert!(tiles(&[[1., 0.5], [1., 127. / 255.]]).is_none());
        assert!(tiles(&[[1., 0.]]).is_none());
        assert!(tiles(&[[0.5, 0.5]]).unwrap().iter().all(|&r| r == u64::MAX));
    }

    #[test]
    fn cutout_map_preserves_repeat_border_and_shared_triangles() {
        let mut data = vec![0; 4 * N * N];
        data[3] = 255;
        let bounds = alpha_bounds([N as u32; 2], &data, false).unwrap();
        let tiles = bounds.transparent_tiles([[1., 0.5]].into_iter()).unwrap();
        assert_eq!(tiles, bounds.zero_tiles().unwrap());
        for &(x, y) in &[(0, 0), (0, N - 1), (N - 1, 0), (N - 1, N - 1), (1, 1)] {
            assert_eq!(tiles[y] & (1 << x), 0);
        }
        let code = (1 << 2) | (2 << 4);
        let mask = Corners {
            tiles,
            pattern: code | (code << 12),
            faces: None,
        };
        let (data, ids) = mask.bake(7);
        assert_eq!(data.len(), 2 * MAP_BYTES);
        assert_eq!(ids, [0, 1, 0, 1, 0, 1, 0]);
        assert_eq!(data[0] & 3, 2);
        let i = index(10, 8, 0);
        assert_eq!((data[i / 4] >> ((i % 4) * 2)) & 3, 0);
        assert!(data[MAP_BYTES..].iter().all(|&x| x == 0xaa));
    }
}
