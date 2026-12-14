//! Two-level sparse directional shadow maps. Each split always has a
//! complete parent. Fit child pages to the camera's receiver frustum in
//! light space, retaining the full caster depth range in every child.
use super::{Layout, Mat4, Row, View};
use glam::{Vec2, Vec3};

const SIDE: usize = 4;
const DIRECTORY: usize = 103;
const _: () = assert!(DIRECTORY + 4 * SIDE <= super::super::WIDTH);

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
        hits: &[u32; 64],
    ) {
        if !self.paged {
            return;
        }
        let splits = if self.interval.is_some() { 4 } else { 1 };
        let inner = self.inner() as f32;
        let extent = inner * SIDE as f32;
        let pad = (self.tile as f32 - inner) * 0.5;
        header[102] = [extent, pad, 0., 0.];
        let sy = (view.vertical_fov * 0.5).tan();
        let sx = sy * size[0] as f32 / size[1] as f32;
        let world = view.camera.inverse();
        let mut start = self.interval.map_or(view.near, |range| range.0);
        let mut candidates = Vec::with_capacity(splits * SIDE * SIDE);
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
                            (p.truncate() * Vec2::new(0.5, -0.5) + Vec2::splat(0.5)) * SIDE as f32;
                        lo = lo.min(q);
                        hi = hi.max(q);
                    }
                }
            }
            start = end - header[93][split];
            let center = (lo + hi) * 0.5;
            // Quantized priorities avoid reshuffling a whole split for
            // subpixel camera motion. Missing pages keep their parent.
            for id in 0..SIDE * SIDE {
                let origin = Vec2::new((id % SIDE) as f32, (id / SIDE) as f32);
                if (origin + Vec2::ONE).cmple(lo).any() || origin.cmpge(hi).any() {
                    continue;
                }
                let point = origin + Vec2::splat(0.5);
                let score = (point.distance_squared(center) * 8.).round() as usize + split * 6;
                // Quantize visible demand to powers of two so subpixel
                // changes cannot constantly reshuffle competing receivers.
                let rank = hits[split * SIDE * SIDE + id].leading_zeros();
                candidates.push((rank, score, split, id));
            }
        }
        candidates.sort_unstable();
        let available = (self.grid * self.grid) as usize - clip.len();
        candidates.truncate(available);
        // Stable virtual order retains physical slots as counts change.
        candidates.sort_unstable_by_key(|&(_, _, split, id)| (split, id));
        for (_, _, split, id) in candidates {
            let col = id % SIDE;
            let row = id / SIDE;
            let center = Vec3::new(col as f32 * 0.5 - 0.75, 0.75 - row as f32 * 0.5, 0.);
            let scale = extent / self.tile as f32;
            let crop =
                Mat4::from_scale(Vec3::new(scale, scale, 1.)) * Mat4::from_translation(-center);
            header[DIRECTORY + split * SIDE + row][col] = clip.len() as f32;
            clip.push(crop * clip[split]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let mut hits = [0; 64];
        hits[15] = 400;
        layout.refine(&mut clip, &mut header, view, [800, 600], &hits);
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
