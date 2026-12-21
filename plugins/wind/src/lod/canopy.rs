//! Subpixel plant surfaces. Split a spatial tree to a bounded diameter,
//! then fit small triangles from actual source vertices within each cell.
//! The source pose, UVs and smooth normals remain available at each corner.
//! This is an approximation to directional coverage, not an exact mesh
//! decimator. It is never used on a film-quality cut.
use super::{Vec3, Vertex};

#[derive(Clone, Copy)]
struct Facet {
    indices: [u32; 3],
    normal: Vec3,
    area: f32,
    center: Vec3,
}
impl Facet {
    fn at(indices: [u32; 3], v: &[Vertex]) -> Self {
        let [p, q, r] = indices.map(|i| Vec3::from(v[i as usize].position));
        let cross = (q - p).cross(r - p);
        let area = cross.length();
        let normal = if area > 1e-14 {
            cross / area
        } else {
            Vec3::ZERO
        };
        Self {
            indices,
            normal,
            area,
            center: (p + q + r) * (1. / 3.),
        }
    }
}

fn pick(state: &mut u32, n: usize) -> usize {
    *state ^= *state << 13;
    *state ^= *state >> 17;
    *state ^= *state << 5;
    ((u64::from(*state) * n as u64) >> 32) as usize
}

// Cosine-weighted visibility of a surface patch averaged over directions.
// Tracing both sides prevents a branch tube's hidden back faces from
// doubling extinction when several tiny branches are represented together.
fn visibility(v: &[Vertex], faces: &[Facet], area: f32, state: &mut u32) -> f32 {
    if faces.len() < 2 {
        return 1.;
    }
    let mut covered = 0usize;
    let mut j = 0;
    let mut cumulative = faces[0].area;
    const N: usize = 18;
    let offset = (pick(state, 1024) as f32 + 0.5) * (1. / 1024.);
    for i in 0..N {
        let t = (i as f32 + offset) * (area / N as f32);
        while cumulative < t && j + 1 < faces.len() {
            j += 1;
            cumulative += faces[j].area;
        }
        let f = faces[j];
        let [a, b, c] = f.indices.map(|i| Vec3::from(v[i as usize].position));
        let mut u = (pick(state, 1024) as f32 + 0.3) * (1. / 1024.);
        let mut w = (pick(state, 1024) as f32 + 0.3) * (1. / 1024.);
        if u + w > 1. {
            u = 1. - u;
            w = 1. - w;
        }
        let p = a + (b - a) * u + (c - a) * w;
        let random = loop {
            let r = Vec3::new(
                pick(state, 4096) as f32,
                pick(state, 4096) as f32,
                pick(state, 4096) as f32,
            ) * (2. / 4096.)
                - Vec3::ONE;
            let n = r.length_squared();
            if (0.01..=1.).contains(&n) {
                break r / n.sqrt();
            }
        };
        let dir = f.normal + random;
        let mut front = false;
        let mut back = false;
        for (k, test) in faces.iter().enumerate() {
            if k == j {
                continue;
            }
            let den = dir.dot(test.normal);
            if den.abs() < 1e-7 {
                continue;
            }
            let t = (test.center - p).dot(test.normal) / den;
            if if t > 0. { front } else { back } {
                continue;
            }
            let q = p + dir * t;
            let [x, y, z] = test
                .indices
                .map(|idx| Vec3::from(v[idx as usize].position) - q);
            if x.cross(y).dot(test.normal) > 0.
                && y.cross(z).dot(test.normal) > 0.
                && z.cross(x).dot(test.normal) > 0.
            {
                if t > 0. {
                    front = true;
                } else {
                    back = true;
                }
                if front && back {
                    break;
                }
            }
        }
        covered += usize::from(front) + usize::from(back);
    }
    1. - covered as f32 / (2 * N) as f32
}

struct Trial {
    face: Facet,
    score: f32,
}

#[derive(Default)]
struct Reducer {
    pool: Vec<Trial>,
    chosen: Vec<Facet>,
    result: Vec<Facet>,
}

impl Reducer {
    fn fit(&mut self, v: &[Vertex], start: usize, span: f32, seed: u32) {
        let faces = &self.result[start..];
        if faces.len() < 4 || span <= 0. || !span.is_finite() {
            return;
        }
        let area = faces.iter().map(|f| f.area).sum::<f32>();
        if !(area > 0. && area.is_finite()) {
            return;
        }
        let mut rng = seed.wrapping_mul(0x9e3779b1) | 1;
        self.pool.clear();
        let mut best = 0f32;
        // A deterministic pool of candidate triangles. Average normal
        // agreement controls winding. Reject near-collinear triangles
        // which can flip as the three source points bend in the wind.
        let attempts = (faces.len() * 5).clamp(48, 448);
        for _ in 0..attempts {
            let ids = std::array::from_fn(|_| {
                let p = pick(&mut rng, faces.len() * 3);
                faces[p / 3].indices[p % 3]
            });
            let mut face = Facet::at(ids, v);
            if face.area < 1e-9 || face.area > area * 1.06 {
                continue;
            }
            let [a, b, c] = ids.map(|i| Vec3::from(v[i as usize].normal));
            let n = a + b + c;
            if face.normal.dot(n) < 0. {
                face.normal = -face.normal;
                face.indices.swap(1, 2);
            }
            let orient = face.normal.dot(n) * (1. / 3.);
            let [p, q, r] = ids.map(|i| Vec3::from(v[i as usize].position));
            let aspect =
                face.area / (p.distance_squared(q) + q.distance_squared(r) + p.distance_squared(r));
            if !(aspect > 0.008 && orient.is_finite()) {
                continue;
            }
            let score = (1. - orient).max(0.) * 1.45 + 0.21 * (1. - aspect * 3.4641).max(0.);
            self.pool.push(Trial { face, score });
            best = best.max(face.area);
        }
        if self.pool.is_empty() {
            return;
        }
        let mut test_rng = rng;
        let visible = visibility(v, faces, area, &mut test_rng);
        // Start with visible area plus a share of the overlapped area,
        // then correct once using the measured self-occlusion of the fit.
        let mut estimate = area * (0.3 + 0.7 * visible);
        let count = (area / (best * 0.77)).ceil() as usize;
        if count == 0 || count > 96 || count * 4 > faces.len() * 3 || self.pool.len() < count {
            return;
        }
        let state = rng;
        for attempt in 0..2 {
            rng = state;
            self.chosen.clear();
            let cell = estimate / (count as f32);
            let inv_span = 1. / (span * span);
            let mut used = 0.;
            let mut k = 0usize;
            let mut cumulative = faces[0].area;
            let offset = pick(&mut rng, 1024) as f32 / 1024.;
            for i in 0..count {
                let t = (i as f32 + offset) * area / (count as f32);
                while cumulative < t && k + 1 < faces.len() {
                    k += 1;
                    cumulative += faces[k].area;
                }
                let wanted = faces[k];
                let target = (cell * (i + 1) as f32 - used).clamp(0.5 * cell, 1.5 * cell);
                let mut score = f32::MAX;
                let mut selected = 0;
                for (j, sample) in self.pool.iter().enumerate() {
                    let f = sample.face;
                    let over = (f.area - target).abs() / cell;
                    let loss = sample.score
                        + over * (if i + 1 == count { 14. } else { 1.7 })
                        + 0.55 * (1. - wanted.normal.dot(f.normal).abs())
                        + 0.7 * wanted.center.distance_squared(f.center) * inv_span;
                    if loss < score
                        && !self
                            .chosen
                            .iter()
                            .any(|a| a.indices.iter().all(|i| f.indices.contains(i)))
                    {
                        score = loss;
                        selected = j;
                    }
                }
                if score == f32::MAX {
                    return;
                }
                let chosen = self.pool.swap_remove(selected).face;
                used += chosen.area;
                self.chosen.push(chosen);
            }
            let cut_vis = visibility(v, &self.chosen, used, &mut test_rng);
            let target = area * visible;
            let delivered = used * cut_vis;
            if (attempt == 1 && (used - area).abs() <= area * 0.09)
                || (delivered - target).abs() <= target * 0.085
                || (attempt == 1
                    && (delivered - target).abs() <= target * 0.35
                    && used >= area * 0.4
                    && used <= area * 1.055)
            {
                self.result.truncate(start);
                self.result.extend_from_slice(&self.chosen);
                return;
            }
            if attempt >= 1 || cut_vis == 0. {
                return;
            }
            estimate = (target / cut_vis).min(area * 1.01);
            self.pool
                .extend(self.chosen.iter().map(|&face| Trial { face, score: 1. }));
        }
    }
}
#[derive(Clone, Copy)]
struct Box3 {
    lo: Vec3,
    hi: Vec3,
}
impl Box3 {
    fn bounds(v: &[Vertex], f: &[Facet]) -> Self {
        let mut lo = Vec3::INFINITY;
        let mut hi = Vec3::NEG_INFINITY;
        for &t in f {
            for i in t.indices {
                let p = v[i as usize].position.into();
                lo = lo.min(p);
                hi = hi.max(p);
            }
        }
        Self { lo, hi }
    }
}
fn visit(
    v: &[Vertex],
    faces: &mut [Facet],
    base: usize,
    limits: &[f32],
    out: &mut [Vec<u32>],
    reduce: &mut Reducer,
) {
    let bounds = Box3::bounds(v, faces);
    let sides = bounds.hi - bounds.lo;
    let span = sides.length();
    // Conservative pre-deformation error. Both the input and its
    // replacement lie in this box, including all triangle interiors.
    let level = limits.partition_point(|l| *l < span);
    let start = reduce.result.len();
    if (faces.len() >= 12 && level > 0) || faces.len() > 48 {
        let axis = sides.max_position();
        let n = faces.len() / 2;
        faces.select_nth_unstable_by(n, |a, b| a.center[axis].total_cmp(&b.center[axis]));
        let (first, second) = faces.split_at_mut(n);
        let lower = &limits[..level];
        visit(v, first, base, lower, out, reduce);
        visit(v, second, base + n, lower, out, reduce);
    } else {
        for buf in &mut out[..level] {
            buf.extend(faces.iter().flat_map(|f| f.indices));
        }
        reduce.result.extend(faces.iter().copied());
    }
    if level < limits.len() || limits.is_empty() {
        reduce.fit(v, start, span, base as u32);
        for buf in &mut out[level..limits.len()] {
            buf.extend(reduce.result[start..].iter().flat_map(|f| f.indices));
        }
    }
}

pub(super) fn cuts(v: &[Vertex], tri: &[u32], limits: &[f32]) -> Vec<Vec<u32>> {
    if limits.is_empty() {
        return Vec::new();
    }
    let mut out = vec![Vec::new(); limits.len()];
    let mut faces = tri
        .as_chunks::<3>()
        .0
        .iter()
        .map(|&t| Facet::at(t, v))
        .collect::<Vec<_>>();
    visit(v, &mut faces, 0, limits, &mut out, &mut Reducer::default());
    out
}
