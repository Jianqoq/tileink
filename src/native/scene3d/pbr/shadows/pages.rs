//! Two-level sparse directional shadow maps. Each split always has a
//! complete parent. Fit child pages to the camera's receiver frustum in
//! light space, retaining the full caster depth range in every child.
use super::{Layout, Mat4, Row, View};
use glam::{Vec2, Vec3};

const SIDE: usize = 4;
const DIRECTORY: usize = 103;
const _: () = assert!(DIRECTORY + 4 * SIDE <= super::super::WIDTH);

// Keep the retiring projection until it has faded back to the full
// parent. Only then reuse its slot. A cancelled eviction reverses smoothly.
// Each viewport commits its own state after successful frame submission.
const STEPS: u8 = 4;
#[derive(Clone, Copy)]
pub(in crate::native::scene3d::pbr) struct Residency {
    levels: [u8; 256],
    // A surviving page keeps its atlas location even if another page's
    // priority changes. Swap only a trailing survivor to fill a hole.
    slots: [u16; 32],
    side: usize,
    initialized: bool,
}

impl Default for Residency {
    fn default() -> Self {
        Self {
            levels: [0; 256],
            slots: [u16::MAX; 32],
            side: 0,
            initialized: false,
        }
    }
}

impl Residency {
    fn advance(&mut self, wanted: &[usize], capacity: usize) -> Vec<(usize, u8)> {
        let capacity = capacity.min(self.slots.len());
        let mut selected = Vec::with_capacity(capacity);
        let mut requested = [false; 256];
        for &id in wanted {
            requested[id] = true;
        }
        for (id, level) in self.levels.iter_mut().enumerate() {
            if *level == 0 {
                continue;
            }
            if requested[id] {
                *level = (*level + 1).min(STEPS);
            } else {
                *level -= 1;
            }
            if *level > 0 && selected.len() < capacity {
                selected.push((id, *level));
            } else {
                *level = 0;
            }
        }
        for &id in wanted {
            if selected.len() == capacity {
                break;
            }
            if self.levels[id] == 0 {
                self.levels[id] = if self.initialized { 1 } else { STEPS };
                selected.push((id, self.levels[id]));
            }
        }
        self.initialized = true;
        let count = selected.len();
        let mut next = [u16::MAX; 32];
        for (slot, &id) in self.slots[..count].iter().enumerate() {
            if id != u16::MAX && self.levels[id as usize] != 0 {
                next[slot] = id;
            }
        }
        let retained = next;
        let pending = selected
            .iter()
            .map(|&(id, _)| id as u16)
            .filter(|id| !retained[..count].contains(id));
        for (slot, id) in next[..count]
            .iter_mut()
            .filter(|slot| **slot == u16::MAX)
            .zip(pending)
        {
            *slot = id;
        }
        self.slots = next;
        for (entry, &id) in selected.iter_mut().zip(&next) {
            *entry = (usize::from(id), self.levels[id as usize]);
        }
        selected
    }
}

impl Layout {
    /// Reserve local faces first. Leave enough room around each child for
    /// PCSS's 24-texel blocker search and bilinear samples on either side.
    /// An integer scale keeps the fine texel lattice stable when snapped
    /// parent projections move by one texel.
    pub(super) const fn inner(self) -> u32 {
        if self.tile >= 208 {
            3 * self.tile / 4
        } else {
            self.tile / 2
        }
    }
    pub(in crate::native::scene3d::pbr) fn refine(
        self,
        clip: &mut Vec<Mat4>,
        header: &mut Row,
        view: View,
        size: [u32; 2],
        (hits, residency): (&[u32; 256], &mut Residency),
        fine: bool,
    ) {
        if !self.paged {
            *residency = Residency::default();
            return;
        }
        let available = (self.grid * self.grid) as usize - clip.len();
        let side = if fine && available <= 15 { 8 } else { SIDE };
        if residency.side != side {
            *residency = Residency {
                side,
                ..Residency::default()
            };
        }
        let splits = if self.interval.is_some() { 4 } else { 1 };
        let inner = self.inner() as f32;
        let extent = inner * side as f32;
        let pad = (self.tile as f32 - inner) * 0.5;
        // Pack four (relative slot, age) pairs per float in dense mode.
        // Integer padding leaves eight exact fractional bits for the base.
        let base = if side == 8 { clip.len() } else { 0 };
        header[102] = [extent, pad + base as f32 / 256., 0., 0.];
        let sy = (view.vertical_fov * 0.5).tan();
        let sx = sy * size[0] as f32 / size[1] as f32;
        let world = view.camera.inverse();
        let mut start = self.interval.map_or(view.near, |range| range.0);
        let mut candidates = Vec::with_capacity(splits * side * side);
        for (split, &matrix) in clip.iter().take(splits).enumerate() {
            let end = if splits == 1 {
                view.far
            } else {
                header[33][split]
            };
            let light = matrix * world;
            let mut lo = Vec2::splat(f32::INFINITY);
            let mut hi = -lo;
            for depth in [start, end] {
                for x in [-sx, sx] {
                    for y in [-sy, sy] {
                        let p = light.transform_point3(Vec3::new(x, y, -1.) * depth);
                        let q =
                            (p.truncate() * Vec2::new(0.5, -0.5) + Vec2::splat(0.5)) * side as f32;
                        lo = lo.min(q);
                        hi = hi.max(q);
                    }
                }
            }
            // Clip levels overlap in world space, independent of view Z.
            if header[16][3] != 2. {
                start = end - header[93][split];
            }
            let center = (lo + hi) * 0.5;
            // Quantized priorities avoid reshuffling a whole split for
            // subpixel camera motion. Missing pages keep their parent.
            for id in 0..side * side {
                let origin = Vec2::new((id % side) as f32, (id / side) as f32);
                // Water may still be using this projection beyond the
                // camera split. Actual demand outranks the frustum heuristic.
                if hits[split * side * side + id] == 0
                    && ((origin + Vec2::ONE).cmple(lo).any() || origin.cmpge(hi).any())
                {
                    continue;
                }
                let point = origin + Vec2::splat(0.5);
                let score = (point.distance_squared(center) * 8.).round() as usize + split * 6;
                // Quantize visible demand to powers of two so subpixel
                // changes cannot constantly reshuffle competing receivers.
                let rank = hits[split * side * side + id].leading_zeros();
                candidates.push((rank, score, split, id));
            }
        }
        candidates.sort_unstable();

        candidates.truncate(available);
        let wanted: Vec<_> = candidates
            .into_iter()
            .map(|(_, _, split, id)| split * side * side + id)
            .collect();
        for (page, level) in residency.advance(&wanted, available) {
            let split = page / (side * side);
            let id = page % (side * side);
            if split >= splits {
                continue;
            }
            let col = id % side;
            let row = id / side;
            let stride = 2. / side as f32;
            let center = Vec3::new(
                (col as f32 + 0.5) * stride - 1.,
                1. - (row as f32 + 0.5) * stride,
                0.,
            );
            let scale = extent / self.tile as f32;
            let crop =
                Mat4::from_scale(Vec3::new(scale, scale, 1.)) * Mat4::from_translation(-center);
            // Exact binary fraction encodes the remaining parent weight.
            // Integer truncation still yields the physical slot.
            let age = STEPS - level;
            if side == 8 {
                let value = ((clip.len() - base + 1) * 4 + usize::from(age)) as u32;
                let shift = 6 * ((row % 2) * 2 + col % 2);
                header[DIRECTORY + split * 4 + row / 2][col / 2] += (value << shift) as f32;
            } else {
                header[DIRECTORY + split * side + row][col] =
                    clip.len() as f32 + f32::from(age) / f32::from(STEPS);
            }
            clip.push(crop * clip[split]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replacing_a_lower_id_preserves_surviving_physical_slots() {
        let mut r = Residency::default();
        assert_eq!(r.advance(&[2, 8, 9], 3)[1], (8, 4));
        for _ in 0..5 {
            let v = r.advance(&[8, 9, 200], 3);
            assert_eq!(v[1], (8, 4));
            assert_eq!(v[2], (9, 4));
        }
        assert_eq!(r.advance(&[8, 9, 200], 3)[0].0, 200);
    }

    #[test]
    fn packed_pages_use_six_exact_bits_and_keep_the_parent() {
        let mut h = [[0.; 4]; super::super::super::WIDTH];
        let mut clip = vec![Mat4::IDENTITY];
        let layout = Layout {
            tile: 512,
            edge: 1536,
            grid: 3,
            interval: None,
            paged: true,
        };
        let mut hits = [0; 256];
        hits[63] = 400;
        layout.refine(
            &mut clip,
            &mut h,
            View::default(),
            [32; 2],
            (&hits, &mut Residency::default()),
            true,
        );
        assert_eq!(h[102][0], 3072.);
        assert_eq!(h[102][1], 64. + 1. / 256.);
        let word = h[DIRECTORY + 3][3] as u32;
        let slot = (word >> 18) / 4;
        assert!(slot > 0 && (slot as usize) < clip.len());
        assert_eq!(
            clip[slot as usize].transform_point3(Vec3::new(0.875, -0.875, 0.5)),
            Vec3::Z * 0.5
        );
    }

    #[test]
    fn pages_handoff_through_the_complete_parent_with_a_hard_slot_budget() {
        let mut pages = Residency::default();
        let step = |state: &mut Residency, request: usize| {
            let selected = state.advance(&[request], 1);
            assert!(selected.len() <= 1);
            selected.first().copied()
        };
        assert_eq!(step(&mut pages, 2), Some((2, 4)));
        for level in [3, 2, 1] {
            assert_eq!(step(&mut pages, 3), Some((2, level)));
        }
        for level in 1..=4 {
            assert_eq!(step(&mut pages, 3), Some((3, level)));
        }
        assert_eq!(step(&mut pages, 2), Some((3, 3)));
        assert_eq!(step(&mut pages, 3), Some((3, 4)));
        assert!(pages.advance(&[], 0).is_empty());
        assert!(pages.advance(&[3], 0).is_empty());
    }

    #[test]
    fn directory_addresses_padded_children_without_stealing_local_faces() {
        let mut header = [[0.; 4]; super::super::super::WIDTH];
        let view = View {
            camera: Mat4::IDENTITY,
            ..View::default()
        };
        let layout = Layout {
            tile: 512,
            grid: 3,
            edge: 1536,
            interval: None,
            paged: true,
        };
        let mut clip = vec![Mat4::IDENTITY; 7];
        let mut hits = [0; 256];
        hits[15] = 400;
        layout.refine(
            &mut clip,
            &mut header,
            view,
            [800, 600],
            (&hits, &mut Residency::default()),
            false,
        );
        assert!(header[DIRECTORY + 3][3] > 0.);
        assert_eq!(clip.len(), 9);
        let mut pages = Vec::new();
        for y in 0..4 {
            for (x, &entry) in header[DIRECTORY + y].iter().enumerate() {
                let id = entry as usize;
                if id == 0 {
                    continue;
                }
                pages.push(id);
                let p = Vec3::new(x as f32 * 0.5 - 0.75, 0.75 - y as f32 * 0.5, 0.42);
                assert_eq!(clip[id].transform_point3(p), Vec3::new(0., 0., 0.42));
                let edge = clip[id].transform_point3(p + Vec3::X * 0.25);
                assert_eq!(edge.x, 0.75);
            }
        }
        pages.sort_unstable();
        assert_eq!(pages, [7, 8]);
        assert_eq!(header[102], [1536., 64., 0., 0.]);
    }
}
