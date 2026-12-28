//! Static cutouts with repeated, arbitrary UV triangles. The chart table
//! never depends on the material, so it can survive edits to the atlas.
use super::{Coverage, MAP_BYTES, MICRO_TRIANGLES, N, bc7::Bounds};
use std::{collections::HashMap, rc::Rc};

type UvTriangle = [[f32; 2]; 3];
pub(in crate::native) struct Charts {
    uv: Box<[UvTriangle]>,
    faces: Box<[u16]>,
    pub(in crate::native) map_eligible: bool,
}

impl Charts {
    /// Limit micromaps plus indices to the cost of the unindexed vertices.
    /// Small meshes can still share the scene's compact UV lookup even
    /// when baking a micromap per UV triangle would be too expensive.
    pub(in crate::native) fn collect(
        triangles: &[[u32; 3]],
        vertex_bytes: usize,
        uv: impl Fn(u32) -> [f32; 2],
    ) -> Option<Self> {
        let map_limit = triangles.len() * (3 * vertex_bytes - 2) / MAP_BYTES;
        // Allow one small (32 KiB) index and UV table per mesh. Stop
        // scanning unrelated high-entropy meshes once neither budget fits.
        let small_limit = (32usize * 1024).saturating_sub(triangles.len().div_ceil(8) * 16) / 32;
        let budget = map_limit.max(small_limit).min(i16::MAX as usize);
        if budget == 0 || triangles.is_empty() {
            return None;
        }
        let mut ids = HashMap::new();
        let mut unique = Vec::new();
        let mut faces = Vec::with_capacity(triangles.len());
        for face in triangles {
            let corners = face.map(&uv);
            let bits = corners.map(|c| c.map(f32::to_bits));
            let next = unique.len();
            let id = *ids.entry(bits).or_insert(next);
            if id == next {
                if next >= budget {
                    return None;
                }
                unique.push(corners);
            }
            faces.push(id as u16);
        }
        Some(Self {
            map_eligible: unique.len() <= map_limit,
            uv: unique.into(),
            faces: faces.into(),
        })
    }

    pub(in crate::native) fn triangles(&self) -> usize {
        self.faces.len()
    }

    pub(in crate::native) fn rows(&self) -> usize {
        self.faces.len().div_ceil(8) + 2 * self.uv.len()
    }

    /// Eight ordered triangle indices per row followed by two rows per
    /// unique triangle. Retain the vertex bits, including signed zero.
    pub(in crate::native) fn append(&self, data: &mut Vec<[f32; 4]>) {
        let start = data.len();
        data.resize(start + self.faces.len().div_ceil(8), [0.; 4]);
        bytemuck::cast_slice_mut(&mut data[start..])[..self.faces.len()]
            .copy_from_slice(&self.faces);
        for &[[a, b], [c, d], [e, f]] in &self.uv {
            data.extend([[a, b, c, d], [e, f, 0., 0.]]);
        }
    }
}

#[derive(Clone)]
enum Source {
    Blocks(Rc<Bounds>),
    Nearest(Rc<Coverage>),
}

impl PartialEq for Source {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Blocks(a), Self::Blocks(b)) => Rc::ptr_eq(a, b),
            (Self::Nearest(a), Self::Nearest(b)) => Rc::ptr_eq(a, b),
            _ => false,
        }
    }
}
impl Eq for Source {}

#[derive(Clone, PartialEq, Eq)]
pub(in crate::native) struct AlphaTest {
    bounds: Source,
    limit: u8,
    opaque: Option<u8>,
}

impl AlphaTest {
    pub(in crate::native) fn new(bounds: Rc<Bounds>, factor: f32, cutoff: f32) -> Option<Self> {
        // Equality passes the shader's alpha test. Include headroom for
        // floating point interpolation and multiplication before rejecting.
        let rejects = |a: u8| factor * (f32::from(a) / 255.) + 64. * f32::EPSILON < cutoff;
        if !rejects(bounds.lowest()) {
            return None;
        }
        let limit = (bounds.lowest()..=255).rev().find(|&a| rejects(a))?;
        // Keep equality and the rounding interval on the shader path.
        let opaque =
            (limit..=255).find(|&a| factor * (f32::from(a) / 255.) > cutoff + 64. * f32::EPSILON);
        Some(Self {
            bounds: Source::Blocks(bounds),
            limit,
            opaque,
        })
    }
    pub(in crate::native) fn nearest(
        bounds: Rc<Coverage>,
        factor: f32,
        cutoff: f32,
    ) -> Option<Self> {
        let guard = 64. * f32::EPSILON;
        if cutoff <= guard || factor <= 0. {
            return None;
        }
        Some(Self {
            bounds: Source::Nearest(bounds),
            limit: 0,
            opaque: (factor > cutoff + guard).then_some(255),
        })
    }
    pub(in crate::native) const fn point_mask(&self) -> bool {
        matches!(self.bounds, Source::Nearest(_))
    }
    fn write_map(&self, corners: UvTriangle, dst: &mut [u8]) {
        let (size, pad) = match &self.bounds {
            Source::Blocks(b) => (b.size(), 1),
            Source::Nearest(b) => (b.size(), 0),
        };
        let size = size.map(f64::from);
        let axis = |k: usize| {
            let [a, b, c] = corners.map(|uv| f64::from(uv[k]) * size[k]);
            let magnitude = a.abs().max(b.abs()).max(c.abs()).max(size[k]);
            // Wide or ill-conditioned coordinates are left to the shader.
            // This also bounds the signed, unwrapped texel interval below.
            if !magnitude.is_finite() || magnitude >= f64::from(1 << 28) {
                return None;
            }
            let guard = 32. * f64::from(f32::EPSILON) * magnitude + 1e-4;
            let du = (b - a) / N as f64;
            let dv = (c - a) / N as f64;
            let min = 0f64.min(du).min(dv);
            let max = 0f64.max(du).max(dv);
            Some(move |u: usize, v: usize, upper: usize, scale: f64| {
                let origin =
                    a - 0.5 * f64::from(pad) + du * scale * u as f64 + dv * scale * v as f64;
                // The rounding guard is in texels and must not shrink with the triangle.
                let min = min * scale - guard;
                let max = max * scale + guard;
                // The upper triangle reflects the lower one about the
                // diagonal. Include both neighbours of the bilinear filter.
                let (lo, hi) = if upper == 0 {
                    (origin + min, origin + max)
                } else {
                    let opposite = origin + du * scale + dv * scale;
                    (opposite - max, opposite - min)
                };
                (lo.floor() as i32, hi.floor() as i32 + pad)
            })
        };
        let (Some(x), Some(y)) = (axis(0), axis(1)) else {
            return;
        };
        let clear = |u, v, upper, scale| {
            let (l, r) = x(u, v, upper, scale);
            let (t, b) = y(u, v, upper, scale);
            match &self.bounds {
                Source::Blocks(data) => data.transparent([l, t], [r, b], self.limit),
                Source::Nearest(data) => data.all([l, t], [r, b], 1),
            }
        };
        // A nearest-sampled footprint proven uniform at level L-1
        // classifies a complete byte. Recompute the texel guard at the
        // parent scale. Mixed or unsupported regions retain all four tests.
        for (points, byte) in MICRO_TRIANGLES.as_chunks::<4>().0.iter().zip(dst) {
            if let Source::Nearest(data) = &self.bounds {
                let [u, v, upper] = points[0].map(usize::from);
                let parent = ((u & 1) + (v & 1) + upper) / 2;
                let (l, r) = x(u / 2, v / 2, parent, 2.);
                let (t, b) = y(u / 2, v / 2, parent, 2.);
                match data.uniform([l, t], [r, b]) {
                    1 => {
                        *byte = 0;
                        continue;
                    }
                    2 if self.opaque.is_some() => {
                        *byte = 0x55;
                        continue;
                    }
                    _ => {}
                }
            }
            for (i, &[u, v, upper]) in points.iter().enumerate() {
                let (u, v, upper) = (usize::from(u), usize::from(v), usize::from(upper));
                let (l, r) = x(u, v, upper, 1.);
                let (t, b) = y(u, v, upper, 1.);
                let coverage = match &self.bounds {
                    Source::Blocks(data) => {
                        if data.transparent([l, t], [r, b], self.limit) {
                            1
                        } else if self
                            .opaque
                            .is_some_and(|threshold| data.opaque([l, t], [r, b], threshold))
                        {
                            2
                        } else {
                            0
                        }
                    }
                    Source::Nearest(data) => data.uniform([l, t], [r, b]),
                };
                // Opposite corners may lie outside the triangle. Only
                // refine uncertain transparent footprints.
                let (a, b) = (2 * u, 2 * v);
                let mask = 3 << (2 * i);
                if coverage == 1
                    || (coverage != 2
                        && clear(a + 1, b, upper, 0.5)
                        && clear(a, b + 1, upper, 0.5)
                        && clear(a + upper, b + upper, 0, 0.5)
                        && clear(a + upper, b + upper, 1, 0.5))
                {
                    *byte &= !mask;
                } else if coverage == 2 && self.opaque.is_some() {
                    // Change the initial unknown state (10) to opaque (01).
                    *byte ^= mask;
                }
            }
        }
    }
}

#[derive(Clone)]
pub(in crate::native) struct Indexed {
    pub charts: Rc<Charts>,
    pub test: AlphaTest,
}

impl PartialEq for Indexed {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.charts, &other.charts) && self.test == other.test
    }
}
impl Eq for Indexed {}

impl Indexed {
    pub(super) fn bake(&self, count: u32) -> (Vec<u8>, Vec<u16>) {
        debug_assert_eq!(self.charts.faces.len(), count as usize);
        let mut maps = vec![0xaa; self.charts.uv.len() * MAP_BYTES];
        for (&uv, dst) in self
            .charts
            .uv
            .iter()
            .zip(maps.as_chunks_mut::<MAP_BYTES>().0)
        {
            self.test.write_map(uv, dst);
        }
        (maps, self.charts.faces.to_vec())
    }
}

#[cfg(test)]
mod tests {
    use super::super::index;
    use super::*;

    #[test]
    fn cutout_siblings_cover_the_parent_once_in_hardware_order() {
        for (i, family) in MICRO_TRIANGLES.as_chunks::<4>().0.iter().enumerate() {
            let [x, y, top] = family[0].map(usize::from);
            let (a, b) = (x & !1, y & !1);
            let side = ((x & 1) + (y & 1) + top) / 2;
            let mut expected = [
                [a + 1, b, side],
                [a, b + 1, side],
                [a + side, b + side, 0],
                [a + side, b + side, 1],
            ];
            expected.sort_unstable_by_key(|&[u, v, upper]| index(u, v, upper));
            for (j, &[u, v, upper]) in expected.iter().enumerate() {
                assert_eq!(index(u, v, upper), 4 * i + j);
                assert_eq!(family[j].map(usize::from), [u, v, upper]);
            }
        }
    }

    #[test]
    fn cutout_map_index_preserves_corner_order_and_caps_low_reuse() {
        let tris = [[0u32, 1, 2], [2, 1, 0], [3, 4, 5]].repeat(16);
        let uv = |i| [[-0.1, 0.], [0.3, 2.75], [0.6, -2.5]][(i % 3u32) as usize];
        assert!(!Charts::collect(&tris[..12], 32, uv).unwrap().map_eligible);
        let unique: Vec<_> = (0..2048).map(|i| [i, 0, 1]).collect();
        assert!(Charts::collect(&unique, 32, |i| [i as f32, 0.]).is_none());
        let charts = Charts::collect(&tris, 32, uv).unwrap();
        assert!(charts.map_eligible);
        assert_eq!(charts.uv.len(), 2);
        for (index, src) in charts.faces.iter().zip(&tris) {
            assert_eq!(charts.uv[usize::from(*index)], src.map(uv));
        }
    }

    #[test]
    fn cutout_map_separates_opposite_sides_of_the_diagonal() {
        // The first cell covers 16 x 16 texels. The two triangles have the
        // same bounding box, but only one can sample the opaque corner.
        let corners = [[0., 0.], [16., 0.], [0., 16.]];
        for (block, expected) in [(3 * 16 + 3, [0, 2]), (0, [2, 0]), (16 + 2, [2, 2])] {
            let mut bytes = 64u128.to_le_bytes().repeat(16 * 16);
            bytes[16 * block] = 1;
            let bounds = Bounds::new([64, 64], &bytes).unwrap();
            let test = AlphaTest::new(bounds, 1., 0.5).unwrap();
            let mut map = [0xaa; MAP_BYTES];
            test.write_map(corners, &mut map);
            for (upper, state) in expected.into_iter().enumerate() {
                let i = index(0, 0, upper);
                assert_eq!((map[i / 4] >> (2 * (i % 4))) & 3, state);
            }
        }
    }

    #[test]
    fn cutout_map_accepts_only_proven_opaque_footprints() {
        let mut bytes = 64u128.to_le_bytes().repeat(2);
        bytes[16] = 1;
        let bounds = Bounds::new([8, 4], &bytes).unwrap();
        let covered = AlphaTest::new(bounds.clone(), 1., 0.5).unwrap();
        let equal = AlphaTest::new(bounds, 0.5, 0.5).unwrap();
        let bake = |test: &AlphaTest, u| {
            let mut map = [0xaa; MAP_BYTES];
            test.write_map([[u, 0.25]; 3], &mut map);
            map
        };
        assert_eq!(bake(&covered, 0.75), [0x55; MAP_BYTES]);
        assert_eq!(bake(&covered, -0.25), [0x55; MAP_BYTES]);
        assert_eq!(bake(&covered, 0.5), [0xaa; MAP_BYTES]);
        assert_eq!(bake(&covered, 1.), [0xaa; MAP_BYTES]);
        assert_eq!(bake(&equal, 0.75), [0xaa; MAP_BYTES]);
        assert_eq!(bake(&covered, 0.25), [0; MAP_BYTES]);
    }

    #[test]
    fn cutout_map_bounds_rotated_triangles_and_diagonals_at_repeat_seams() {
        let mut bytes = 64u128.to_le_bytes().repeat(16 * 8);
        for i in (1..128).step_by(5) {
            bytes[i * 16] = 1; // RGB-only block, opaque
        }
        let bounds = Bounds::new([64, 32], &bytes).unwrap();
        assert!(AlphaTest::new(bounds.clone(), 1., 1. / 255.).is_none());
        let test = AlphaTest::new(bounds, 1., 0.5).unwrap();
        let corners = [[-0.51, -1.5], [1.0, 1.25], [-0.13, 0.375]];
        let mut map = [0xaa; MAP_BYTES];
        test.write_map(corners, &mut map);
        let mut transparent = 0;
        for y in 0..N {
            for x in 0..(N - y) {
                for top in 0..=usize::from(x + y + 1 < N) {
                    let i = index(x, y, top);
                    if (map[i / 4] >> (2 * (i % 4))) & 3 != 0 {
                        continue;
                    }
                    transparent += 1;
                    // Independent brute-force check of the four texels at
                    // each vertex of the lower or reflected upper triangle.
                    for (dx, dy) in [(0, 0), (1, 0), (0, 1)] {
                        let u = (x + (dx ^ top)) as f32 / N as f32;
                        let v = (y + (dy ^ top)) as f32 / N as f32;
                        let texel = |k: usize, n: f32| {
                            let [a, b, c] = corners.map(|uv| uv[k]);
                            let t = (a * (1. - u - v) + b * u + c * v) * n - 0.5;
                            (t.floor() as i32).rem_euclid(n as i32) as usize
                        };
                        for s in [texel(0, 64.), (texel(0, 64.) + 1) % 64] {
                            for t in [texel(1, 32.), (texel(1, 32.) + 1) % 32] {
                                assert_eq!(bytes[(t / 4 * 16 + s / 4) * 16], 64);
                            }
                        }
                    }
                }
            }
        }
        assert!(transparent > 0 && transparent < N * N);
    }
}
