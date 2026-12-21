//! Preserve disconnected blades, their tips and their longitudinal folds.
//! Recognize complete, isolated triangle ribbons. Other faces, including
//! a ribbon split between draw packets, are copied without modification.
use super::{PoseLevel, Vec3, Vertex};

#[derive(Clone, Copy)]
struct Ribbon {
    first: usize,
    end: usize,
    base: usize,
    width: usize,
    rows: usize,
}

fn ribbon(triangles: &[[u32; 3]], start: usize, incidence: &[u32]) -> Option<Ribbon> {
    let base = triangles[start][0] as usize;
    let mut at = start;
    let mut width = 1;
    while triangles.get(at)
        == Some(&[
            base as u32,
            (base + width) as u32,
            (base + width + 1) as u32,
        ])
    {
        width += 1;
        at += 1;
    }
    if width < 2 {
        return None;
    }
    let mut rows = 1;
    loop {
        let top = (base + 1 + (rows - 1) * width) as u32;
        let bottom = top + width as u32;
        if triangles.get(at + 1) == Some(&[top + 1, bottom, bottom + 1]) {
            for j in 0..width as u32 - 1 {
                if triangles.get(at) != Some(&[top + j, bottom + j, top + j + 1])
                    || triangles.get(at + 1) != Some(&[top + j + 1, bottom + j, bottom + j + 1])
                {
                    return None;
                }
                at += 2;
            }
            rows += 1;
        } else {
            if rows < 3 {
                return None;
            }
            for j in 0..width as u32 - 1 {
                if triangles.get(at) != Some(&[top + j, bottom, top + j + 1]) {
                    return None;
                }
                at += 1;
            }
            // A face from elsewhere sharing even one edge vertex means
            // that this is a patch of a larger surface. Never open a crack.
            if incidence[bottom as usize + 1] - incidence[base] != ((at - start) * 3) as u32 {
                return None;
            }
            return Some(Ribbon {
                first: start,
                end: at,
                base,
                width,
                rows,
            });
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Area {
    total: f32,
    oriented: Vec3,
}

impl Area {
    fn add(&mut self, a: Vec3, b: Vec3, c: Vec3) {
        let n = (b - a).cross(c - a);
        self.total += n.length();
        self.oriented += n;
    }
}

struct Patch<'a> {
    points: &'a [Vertex],
    width: usize,
    length: &'a [f32],
}

impl Patch<'_> {
    fn point(&self, row: usize, col: usize) -> Vec3 {
        self.points[row * self.width + col].position.into()
    }

    // Replacing adjacent strips by one ruled patch gives two piecewise
    // linear surfaces over the same parameter domain. Maximum displacement
    // occurs at a vertex or where the new diagonal crosses an old edge.
    fn chord(&self, lo: usize, hi: usize, limit: f32) -> bool {
        let span = self.length[hi] - self.length[lo];
        if span <= 0. {
            return false;
        }
        let mut original = Area::default();
        let mut reduced = Area::default();
        for j in 0..self.width - 1 {
            let (a, b) = (self.point(lo, j), self.point(lo, j + 1));
            let (c, d) = (self.point(hi, j), self.point(hi, j + 1));
            reduced.add(a, c, b);
            reduced.add(b, c, d);
            let (mut x, mut y, mut t) = (a, b, 0.);
            for row in lo + 1..=hi {
                let (z, w) = (self.point(row, j), self.point(row, j + 1));
                let u = (self.length[row] - self.length[lo]) / span;
                if u <= t {
                    return false;
                }
                if row < hi
                    && (a.lerp(c, u).distance_squared(z) > limit
                        || b.lerp(d, u).distance_squared(w) > limit
                        || b.lerp(c, u).distance_squared(w.lerp(z, u)) > limit)
                {
                    return false;
                }
                if row > lo + 1 && row < hi {
                    let v = t / (1. + t - u);
                    if b.lerp(c, v).distance_squared(y.lerp(z, v)) > limit {
                        return false;
                    }
                }
                original.add(x, z, y);
                original.add(y, z, w);
                (x, y, t) = (z, w, u);
            }
        }
        // Position alone can permit a straight chord through a folded
        // silhouette. Bound both surface loss and projected area change.
        original.total > 0.
            && (original.total - reduced.total).abs() <= 0.035 * original.total
            && original.oriented.distance(reduced.oriented) <= 0.055 * original.total
    }
}

fn reduce(r: Ribbon, vertices: &[Vertex], limit: f32, lengths: &mut Vec<f32>, dst: &mut Vec<u32>) {
    let first = r.base + 1;
    let v = &vertices[first..first + r.width * r.rows];
    lengths.clear();
    lengths.push(0.);
    let mut distance = 0.;
    for row in 1..r.rows {
        let mut d = 0.;
        for j in 0..r.width {
            let i = row * r.width + j;
            d += Vec3::from(v[i].position).distance(Vec3::from(v[i - r.width].position));
        }
        distance += d;
        lengths.push(distance);
    }
    let patch = Patch {
        points: v,
        width: r.width,
        length: lengths,
    };
    let mut row = 0;
    while row + 1 < r.rows {
        // A serrated edge can fail a short chord while accepting a
        // longer one. Search from the far end of a bounded window.
        let mut next = (row + 32).min(r.rows - 1);
        while next > row + 1 && !patch.chord(row, next, limit) {
            next -= 1;
        }
        let a = (first + row * r.width) as u32;
        let b = (first + next * r.width) as u32;
        for j in 0..r.width as u32 - 1 {
            dst.extend([a + j, b + j, a + j + 1, a + j + 1, b + j, b + j + 1]);
        }
        row = next;
    }
}

pub(super) fn simplify(
    vertices: &[Vertex],
    indices: &[u32],
    factor: f32,
) -> Option<Vec<PoseLevel>> {
    let triangles = indices.as_chunks::<3>().0;
    let mut incidence = vec![0; vertices.len() + 1];
    let mut lo = Vec3::splat(f32::INFINITY);
    let mut hi = Vec3::splat(f32::NEG_INFINITY);
    for &i in indices {
        incidence[i as usize + 1] += 1;
        let p = vertices[i as usize].position.into();
        lo = lo.min(p);
        hi = hi.max(p);
    }
    for i in 1..incidence.len() {
        incidence[i] += incidence[i - 1];
    }
    let mut strips = Vec::new();
    let mut at = 0;
    while at < triangles.len() {
        if let Some(r) = ribbon(triangles, at, &incidence) {
            at = r.end;
            strips.push(r);
        } else {
            at += 1;
        }
    }
    if strips.is_empty() {
        return None;
    }
    let mut levels = Vec::new();
    let mut count = indices.len();
    let extent = (hi - lo).max_element();
    let mut lengths = Vec::new();
    for scale in [0.0002, 0.0006, 0.002, 0.006, 0.02, 0.06] {
        let tolerance = extent * scale;
        let error = tolerance * factor;
        if !(error > 0. && error.is_finite()) {
            break;
        }
        let mut dst = Vec::with_capacity(count);
        let mut cursor = 0;
        for &r in &strips {
            dst.extend_from_slice(&indices[cursor..(r.first + r.width - 1) * 3]);
            reduce(r, vertices, tolerance * tolerance, &mut lengths, &mut dst);
            cursor = (r.end - (r.width - 1)) * 3;
        }
        dst.extend_from_slice(&indices[cursor..]);
        if dst.len() * 10 <= count * 9 {
            count = dst.len();
            levels.push(PoseLevel {
                indices: dst,
                error,
            });
        }
    }
    Some(levels)
}
