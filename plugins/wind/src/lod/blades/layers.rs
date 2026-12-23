//! Fit the optical response of nearby sheets together, but never join their
//! geometry. Each simplification keeps the original root, tip, folds, UVs,
//! wind pivots and normal fans. Only the index list changes.
use super::{Blade, Motion, PoseLevel, Source, Surface, Vec3, amplitudes, topology};
use std::ops::Range;

// Antipodal pairs on the faces, edges and corners of a cube.
const DIRS: [Vec3; 13] = [
    Vec3::X,
    Vec3::Y,
    Vec3::Z,
    Vec3::new(1., 1., 0.),
    Vec3::new(1., -1., 0.),
    Vec3::new(1., 0., 1.),
    Vec3::new(1., 0., -1.),
    Vec3::new(0., 1., 1.),
    Vec3::new(0., 1., -1.),
    Vec3::new(1., 1., 1.),
    Vec3::new(1., 1., -1.),
    Vec3::new(1., -1., 1.),
    Vec3::new(1., -1., -1.),
];
type Areas = [f32; 13];
fn projections(faces: &[[u32; 3]], surface: &Surface) -> Areas {
    let mut area = [0.; 13];
    for tri in faces {
        let [a, b, c] = tri.map(|i| Vec3::from(surface.vertices[i as usize].position));
        let n = (b - a).cross(c - a) * 0.5;
        for (x, d) in area.iter_mut().zip(DIRS) {
            *x += n.dot(d).abs();
        }
    }
    area
}

#[derive(Clone, Copy)]
struct Layers {
    clear: Areas,
    through: Areas,
}
impl Layers {
    fn empty() -> Self {
        Self {
            clear: [1.; 13],
            through: [1.; 13],
        }
    }
    fn add(&mut self, area: Areas, footprint: Areas, tau: f32) {
        for i in 0..13 {
            let q = (area[i] / footprint[i]).min(1.);
            self.clear[i] *= 1. - q;
            self.through[i] *= 1. - q * (1. - tau);
        }
    }
    fn accepts(&self, fit: &Self, footprint: Areas, tolerance: f32) -> bool {
        let (mut cover, mut transmitted, mut weight) = (0., 0., 0.);
        for (i, f) in footprint.into_iter().enumerate() {
            let w = f / DIRS[i].length();
            let c = self.clear[i] - fit.clear[i];
            cover += w * c.abs();
            transmitted += w * (self.through[i] - fit.through[i] - c).abs();
            weight += w * (1. - self.clear[i]);
        }
        weight > 0. && cover.max(transmitted) <= tolerance * weight
    }
}

struct Sheet {
    range: Range<usize>,
    width: usize,
    lo: Vec3,
    hi: Vec3,
    slack: f32,
    size: f32,
    area: Areas,
}

impl Blade<'_> {
    fn sheet(&self, width: usize, range: Range<usize>, faces: &[[u32; 3]]) -> Option<Sheet> {
        let root = Vec3::from(self.point(0).position);
        let axis = self.point(1).axis;
        Vec3::from(axis).try_normalize()?;
        let mut lo = root;
        let mut hi = root;
        let mut spread = 0f32;
        let mut reach = 0f32;
        for i in 1..self.ids.len() {
            let p = self.point(i);
            if p.axis != axis || p.pendant != self.point(0).pendant || p.arm == [0.; 3] {
                return None;
            }
            let x = Vec3::from(p.position);
            let arm = Vec3::from(p.arm);
            lo = lo.min(x);
            hi = hi.max(x);
            reach = reach.max(arm.length());
            spread = spread.max(root.distance(x - arm));
        }
        if spread > 0.001 * reach {
            return None;
        }
        // A needle may be long yet project very little area. Scale the
        // geometric budget by the side of an equal-area square, bounded
        // by the diagonal even on a strongly folded strip.
        let area = projections(faces, self.surface);
        let size = area
            .iter()
            .zip(DIRS)
            .map(|(a, d)| a / d.length())
            .fold(0f32, f32::max)
            .sqrt()
            .min(lo.distance(hi));
        Some(Sheet {
            range,
            width,
            lo,
            hi,
            slack: self.motion.pivot_error(spread, reach, self.flutter),
            size,
            area,
        })
    }
}

fn triangles(ids: &[u32], width: usize, rows: &[usize], faces: &mut Vec<[u32; 3]>) {
    faces.clear();
    topology::triangles(0, width, rows.len(), faces);
    for id in faces.as_flattened_mut() {
        let i = *id as usize;
        *id = if i == 0 {
            ids[0]
        } else if i > rows.len() * width {
            ids[ids.len() - 1]
        } else {
            ids[1 + rows[(i - 1) / width] * width + (i - 1) % width]
        };
    }
}

// Treat the ends as rows collapsed onto one point. In each column the
// difference between the old and new piecewise linear patches is affine
// on every triangle intersection. Test the old vertices plus crossings
// of the new diagonal with old horizontal and diagonal edges.
fn deviation(s: &Surface, ids: &[u32], w: usize, keep: &[usize], limit: f32) -> Option<f32> {
    let end = (ids.len() - 2) / w + 1;
    let pos = |r: usize, j: usize| {
        let id = if r == 0 {
            ids[0]
        } else if r == end {
            ids[ids.len() - 1]
        } else {
            ids[1 + (r - 1) * w + j]
        };
        Vec3::from(s.vertices[id as usize].position)
    };
    let mut max = 0f32;
    let mut lo = 0;
    for hi in keep.iter().map(|&r| r + 1).chain([end]) {
        if hi > lo + 1 {
            let n = (hi - lo) as f32;
            for j in 0..w - 1 {
                let (a, b, c, d) = (pos(lo, j), pos(lo, j + 1), pos(hi, j), pos(hi, j + 1));
                for k in lo + 1..hi {
                    let t = (k - lo) as f32 / n;
                    let (x, y) = (pos(k, j), pos(k, j + 1));
                    max = max
                        .max(a.lerp(c, t).distance_squared(x))
                        .max(b.lerp(d, t).distance_squared(y))
                        .max(b.lerp(c, t).distance_squared(y.lerp(x, t)));
                    if k > lo + 1 {
                        let u = (k - lo - 1) as f32 / (n - 1.);
                        max = max.max(b.lerp(c, u).distance_squared(pos(k - 1, j + 1).lerp(x, u)));
                    }
                    if max > limit * limit {
                        return None;
                    }
                }
            }
        }
        lo = hi;
    }
    Some(max.sqrt())
}

#[derive(Default)]
struct Scratch {
    rows: Vec<usize>,
    faces: Vec<[u32; 3]>,
    fitted: Vec<[u32; 3]>,
}

impl Scratch {
    fn fit(
        &mut self,
        s: &Surface,
        sheet: &Sheet,
        ids: &[u32],
        limit: f32,
        tolerance: f32,
    ) -> Option<(Areas, f32)> {
        let width = sheet.width;
        let n = (ids.len() - 2) / width;
        let weight = sheet.area.iter().sum::<f32>();
        if weight <= 0. || !weight.is_finite() || limit <= sheet.slack {
            return None;
        }
        let mut best = None;
        let mut cost = f32::INFINITY;
        // Small ribbons can be searched exhaustively. On larger strips
        // bound work by trying successively finer, evenly spaced cuts.
        for rows in [1, 2, 3, 4, 6, 8, 12, 16, 24, 32] {
            if rows >= n {
                break;
            }
            let variants = if n <= 5 { 1usize << n } else { 1 };
            for mask in 0..variants {
                self.rows.clear();
                if variants == 1 {
                    self.rows.extend(
                        (0..rows).map(|i| ((i + 1) * (n + 1) + rows.div_ceil(2)) / (rows + 1) - 1),
                    );
                } else {
                    if mask.count_ones() != rows as u32 {
                        continue;
                    }
                    self.rows.extend((0..n).filter(|i| mask & (1 << i) != 0));
                }
                let Some(err) = deviation(s, ids, width, &self.rows, limit - sheet.slack) else {
                    continue;
                };
                triangles(ids, width, &self.rows, &mut self.faces);
                let a = projections(&self.faces, s);
                let loss = a
                    .iter()
                    .zip(sheet.area)
                    .map(|(x, y)| (x - y).abs())
                    .sum::<f32>()
                    / weight;
                if loss <= tolerance && loss < cost {
                    best = Some((a, err + sheet.slack));
                    self.fitted.clone_from(&self.faces);
                    cost = loss;
                }
            }
            if best.is_some() {
                break;
            }
        }
        best
    }
}

struct Sheets {
    ids: Vec<u32>,
    sheets: Vec<Sheet>,
    owner: Vec<u32>,
    groups: Vec<Vec<usize>>,
}

impl Sheets {
    fn gather(src: &Source, s: &Surface, degree: &[u32]) -> Option<Self> {
        let motion = Motion::measure(src, &s.map);
        let fans = topology::Fans::new(&s.indices, s.vertices.len());
        let mut owner = vec![u32::MAX; s.map.len()];
        let mut seen = vec![u32::MAX; degree.len()];
        let mut ids = Vec::new();
        let mut sheets = Vec::new();
        let mut strip = Vec::new();
        let mut faces = Vec::new();
        let mut total = 0f64;
        for root in 0..s.map.len() {
            if src.points[s.map[root] as usize].arm != [0.; 3] || owner[root] != u32::MAX {
                continue;
            }
            let Some(w) = fans.strip(root as u32, &mut strip, &mut seen, &s.map, degree) else {
                continue;
            };
            if strip.len() < 2 + 2 * w || strip.iter().any(|&i| owner[i as usize] != u32::MAX) {
                continue;
            }
            let blade = Blade {
                ids: &strip,
                surface: s,
                points: &src.points,
                motion,
                flutter: amplitudes(src.maximum)[1],
            };
            faces.clear();
            topology::triangles(0, w, (strip.len() - 2) / w, &mut faces);
            for i in faces.as_flattened_mut() {
                *i = strip[*i as usize];
            }
            let Some(sh) = blade.sheet(w, ids.len()..ids.len() + strip.len(), &faces) else {
                continue;
            };
            for &id in &strip {
                owner[id as usize] = sheets.len() as u32;
            }
            total += f64::from(sh.lo.distance(sh.hi));
            ids.extend_from_slice(&strip);
            sheets.push(sh);
        }
        if sheets.is_empty() {
            return None;
        }
        let cell = (total / sheets.len() as f64) as f32;
        if !(cell > 0. && cell.is_finite()) {
            return None;
        }
        let mut keys = std::collections::HashMap::new();
        let mut groups = Vec::<Vec<usize>>::new();
        for (i, sh) in sheets.iter().enumerate() {
            let key = ((sh.lo + sh.hi) * (0.5 / cell)).floor().as_ivec3();
            let id = *keys.entry(key).or_insert_with(|| {
                groups.push(Vec::new());
                groups.len() - 1
            });
            groups[id].push(i);
        }
        Some(Self {
            ids,
            sheets,
            owner,
            groups,
        })
    }

    fn cut(&self, s: &Surface, relative: f32, tolerance: f32, tau: f32) -> Option<PoseLevel> {
        let mut ranges = vec![0..0; self.sheets.len()];
        let mut faces = Vec::new();
        let mut scratch = Scratch::default();
        let mut error = 0f32;
        for group in &self.groups {
            let (mut lo, mut hi) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
            for &i in group {
                let sh = &self.sheets[i];
                lo = lo.min(sh.lo);
                hi = hi.max(sh.hi);
            }
            let e = hi - lo;
            let box_area = Vec3::new(e.y * e.z, e.x * e.z, e.x * e.y);
            let footprint = DIRS.map(|d| box_area.dot(d.abs()).max(1e-16));
            let mut target = Layers::empty();
            let mut fit = Layers::empty();
            let mut group_error = 0f32;
            let start = faces.len();
            for &i in group {
                let sh = &self.sheets[i];
                let ids = &self.ids[sh.range.clone()];
                target.add(sh.area, footprint, tau);
                if let Some((area, delta)) = scratch.fit(s, sh, ids, relative * sh.size, tolerance)
                {
                    fit.add(area, footprint, tau);
                    let first = faces.len();
                    faces.extend_from_slice(&scratch.fitted);
                    ranges[i] = first..faces.len();
                    group_error = group_error.max(delta);
                } else {
                    fit.add(sh.area, footprint, tau);
                }
            }
            if target.accepts(&fit, footprint, tolerance) {
                error = error.max(group_error);
            } else {
                faces.truncate(start);
                for &i in group {
                    ranges[i] = 0..0;
                }
            }
        }
        if faces.is_empty() || !error.is_finite() {
            return None;
        }
        let mut indices = Vec::new();
        for &t in s.indices.as_chunks::<3>().0 {
            let [a, b, c] = t.map(|id| self.owner[id as usize]);
            if a != b || b != c {
                return None;
            }
            if a == u32::MAX || ranges[a as usize].end == 0 {
                indices.extend(t);
            } else {
                let range = &mut ranges[a as usize];
                indices.extend_from_slice(faces[range.clone()].as_flattened());
                range.start = range.end;
            }
        }
        Some(PoseLevel {
            indices,
            error: error.max(f32::MIN_POSITIVE),
        })
    }
}

pub(in super::super) fn levels(
    src: &Source,
    surface: &Surface,
    degree: &[u32],
    tau: f32,
) -> Vec<PoseLevel> {
    let Some(sheets) = Sheets::gather(src, surface, degree) else {
        return Vec::new();
    };
    let mut steps = Vec::<PoseLevel>::new();
    // Relative limits are fractions of each blade's effective side. The public
    // level error is the measured worst displacement in local units.
    // Cap shape change independently of screen error. Even a distant
    // silhouette can reveal a large change in one blade as it rotates.
    for (relative, tolerance) in [(1. / 32., 0.0125), (1. / 16., 0.025)] {
        let Some(level) = sheets.cut(surface, relative, tolerance, tau) else {
            continue;
        };
        while steps
            .last()
            .is_some_and(|l| l.error >= level.error && l.indices.len() >= level.indices.len())
        {
            steps.pop();
        }
        let count = steps
            .last()
            .map_or(surface.indices.len(), |l| l.indices.len());
        if steps.last().is_none_or(|l| l.error < level.error)
            && level.indices.len() * 10 <= count * 9
        {
            steps.push(level);
        }
    }
    steps
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layered_clear_and_diffuse_are_distinct() {
        let mut pair = Layers::empty();
        let footprint = [2.; 13];
        for _ in 0..2 {
            pair.add([1.; 13], footprint, 0.5);
        }
        assert_eq!(pair.clear, [0.25; 13]);
        assert_eq!(pair.through, [0.5625; 13]);
        // Equal projected coverage does not imply equal diffuse throughput.
        let mut merged = Layers::empty();
        merged.add([1.5; 13], footprint, 0.5);
        assert_eq!(pair.clear, merged.clear);
        assert!(!pair.accepts(&merged, footprint, 0.05));
        assert!(pair.accepts(&pair, footprint, 0.));
    }
}
