//! Reciprocal matching from shuffled link IDs, with periodic boundaries.
//! Each round uses a different tile. Integer transforms preserve the
//! involution, including offsets that are exactly half a tile.
use super::{Enhancements, Settings, pcg};

pub(super) const SIDE: usize = 64;
pub(super) struct Patterns(pub Vec<[u8; 4]>);
impl Patterns {
    pub fn new(s: Settings) -> Self {
        if !s.uses(Enhancements::PAIRS) {
            return Self(Vec::new());
        }
        let mut deltas = vec![[0; 4]; SIDE * SIDE * s.spatial_passes as usize];
        for (i, tile) in deltas
            .as_chunks_mut::<{ SIDE * SIDE }>()
            .0
            .iter_mut()
            .enumerate()
        {
            shuffle(tile, SIDE - 2 * i, s.radius, pcg(s.seed ^ i as u32));
        }
        Self(deltas)
    }

    pub fn neighbor(
        &self,
        s: Settings,
        size: [u32; 2],
        frame: u32,
        pass: u32,
        idx: usize,
    ) -> Option<usize> {
        let [w, h] = size;
        let x = (idx as u32 % w) as i32;
        let y = (idx as u32 / w) as i32;
        let seed = pcg(pcg(frame ^ s.seed) ^ pass);
        let (dx, dy) = if s.uses(Enhancements::PAIRS) {
            let n = SIDE as i32 - 2 * pass as i32;
            let sx = if seed & 1 != 0 { -1 } else { 1 };
            let sy = if seed & 2 != 0 { -1 } else { 1 };
            let swap = seed & 4 != 0;
            let (a, b) = if swap { (y, x) } else { (x, y) };
            let u = (a * sx + ((seed >> 4) & 4095) as i32).rem_euclid(n);
            let v = (b * sy + ((seed >> 16) & 4095) as i32).rem_euclid(n);
            let [r, g, ..] = self.0[(pass as usize * SIDE + v as usize) * SIDE + u as usize];
            let (du, dv) = ((i32::from(r) - 128) * sx, (i32::from(g) - 128) * sy);
            if swap { (dv, du) } else { (du, dv) }
        } else {
            let k = pcg(seed ^ idx as u32);
            let r = s.radius.ceil() as i32;
            let span = (r * 2 + 1) as u32;
            ((k % span) as i32 - r, ((k >> 16) % span) as i32 - r)
        };
        let (xx, yy) = (x + dx, y + dy);
        if xx < 0 || xx >= w as i32 || yy < 0 || yy >= h as i32 || (dx == 0 && dy == 0) {
            return None;
        }
        Some(yy as usize * w as usize + xx as usize)
    }
}
fn shuffle(tile: &mut [[u8; 4]], n: usize, sigma: f32, mut state: u32) {
    let mut links: Vec<usize> = (0..n * n).map(|i| i / 2).collect();
    let inv = 1. / sigma;
    let rounds = (sigma * sigma * 0.5 + inv * (1.46 + inv * (1.76 + 0.656 * inv))).round() as usize;
    for r in 0..rounds {
        for j in (0..n).step_by(2) {
            for i in (0..n).step_by(2) {
                let x = i + (r & 1);
                let y = j + (r & 1);
                let ids = [
                    x + n * y,
                    (x + 1) % n + n * y,
                    x + n * ((y + 1) % n),
                    (x + 1) % n + n * ((y + 1) % n),
                ];
                for k in (1..=3).rev() {
                    state = pcg(state);
                    links.swap(ids[k], ids[(state as usize) % (k + 1)]);
                }
            }
        }
    }
    let mut first = vec![None; n * n / 2];
    for (i, link) in links.into_iter().enumerate() {
        if let Some(j) = first[link] {
            let delta = |a: usize, b: usize| {
                let d = a as i32 - b as i32;
                if d.abs() > n as i32 / 2 {
                    d - d.signum() * n as i32
                } else {
                    d
                }
            };
            let (dx, dy) = (delta(i % n, j % n), delta(i / n, j / n));
            tile[(j / n) * SIDE + j % n] = [(128 + dx) as u8, (128 + dy) as u8, 0, 255];
            tile[(i / n) * SIDE + i % n] = [(128 - dx) as u8, (128 - dy) as u8, 0, 255];
        } else {
            first[link] = Some(i);
        }
    }
}

#[test]
fn matches_are_reciprocal_across_wrapped_tiles() {
    let s = Settings {
        spatial_passes: 8,
        ..Settings::new(super::Strategy::Enhanced)
    };
    let pairs = Patterns::new(s);
    for p in 0..8 {
        for i in 0..131 * 117 {
            if let Some(j) = pairs.neighbor(s, [131, 117], 13, p, i) {
                assert_ne!(j, i);
                assert_eq!(pairs.neighbor(s, [131, 117], 13, p, j), Some(i));
            }
        }
    }
}
