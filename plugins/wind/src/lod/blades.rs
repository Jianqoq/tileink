//! Fit isolated strips about their authored wind pivot. Keep each component
//! separate, with its own orientation, area, and UVs. Finer cuts and the
//! original normal fans never reference a fitted point.
use super::{Hierarchy, Motion, Point, PoseLevel, Source, Surface, Vec3, Vertex, amplitudes};
use std::ops::Range;

pub(super) mod layers;
mod profile;
#[cfg(test)]
mod tests;
mod topology;

struct Blade<'a> {
    ids: &'a [u32],
    surface: &'a Surface,
    points: &'a [Point],
    motion: Motion,
    flutter: f32,
}

impl Blade<'_> {
    fn vertex(&self, i: usize) -> Vertex {
        self.surface.vertices[self.ids[i] as usize]
    }
    fn point(&self, i: usize) -> Point {
        self.points[self.surface.map[self.ids[i] as usize] as usize]
    }

    fn narrow(&self, fitted: &mut Vec<(Point, Vertex)>) -> Option<f32> {
        let last = self.ids.len() - 1;
        let at = |i| self.point(i);
        let root = Vec3::from(at(0).position);
        let point = |i: usize| Vec3::from(at(i).position) - root;
        let stem = point(last);
        let dir = stem.try_normalize()?;
        let axis = at(1).axis;
        Vec3::from(axis).try_normalize()?;
        let mut oriented = Vec3::ZERO;
        let (mut area, mut radius, mut slack, mut reach) = (0f32, 0f32, 0f32, 0f32);
        let length = stem.length();
        for i in 0..=last {
            let p = at(i);
            if p.pendant != at(0).pendant || (i != 0 && p.axis != axis) {
                return None;
            }
            let x = point(i);
            slack = slack.max(x.distance(p.arm.into()));
            reach = reach.max(x.length());
            radius = radius.max(x.distance(dir * x.dot(dir).clamp(0., length)));
            if i + 2 <= last {
                let n = (point(i + 1) - x).cross(point(i + 2) - x);
                oriented += if i % 2 == 0 { n } else { -n };
                area += n.length();
            }
        }
        let broad = oriented.cross(dir).try_normalize()?;
        let normal = dir.cross(broad);
        let half_width = 0.5 * area / length;
        // Reject folded, broad or poorly anchored strips. For a pinched tip
        // the projected signed area can be tiny despite a large unsigned sum.
        if half_width * 8. > length
            || oriented.dot(normal) < 0.97 * area
            || radius + half_width > 0.25 * length
            || slack > length * 0.001
        {
            return None;
        }
        let w = broad * half_width;
        let mut vertices = [0, last - 2, last - 1].map(|i| self.vertex(i));
        let points = [Vec3::ZERO, stem - w, stem + w].map(|r| Point {
            position: (root + r).to_array(),
            arm: r.to_array(),
            axis,
            pendant: at(0).pendant,
        });
        for (vertex, p) in vertices.iter_mut().zip(points) {
            vertex.position = p.position;
            vertex.normal = normal.to_array();
            let arm = Vec3::from(p.arm);
            slack = slack.max((Vec3::from(p.position) - root).distance(arm));
            reach = reach.max(arm.length());
        }
        let [a, b, c] = points.map(|p| Vec3::from(p.position));
        let actual = (b - a).cross(c - a);
        if actual.dot(normal) < 0.999 * area || actual.length() > 1.001 * area {
            return None;
        }
        // Both connected surfaces cover the entire longitudinal interval.
        // Radius + half-width bounds their distance in either direction. A
        // common rotation is an isometry. Allow extra motion at rounded pivots.
        let error = radius + half_width + self.motion.pivot_error(slack, reach, self.flutter);
        fitted.extend(points.into_iter().zip(vertices));
        Some(error)
    }

    // A folded strip needs more than a single area-matched triangle.
    // Keep the root, the tip and cross-sections in the lower, middle and
    // upper part of the blade. Leave an ill-conditioned fit alone.
    fn folded(&self, width: usize, fitted: &mut Vec<(Point, Vertex)>) -> Option<f32> {
        let root = Vec3::from(self.point(0).position);
        let pendant = self.point(0).pendant;
        let axis = self.point(1).axis;
        Vec3::from(axis).try_normalize()?;
        let mut path = Vec::with_capacity(self.ids.len());
        let (mut spread, mut reach) = (0f32, 0f32);
        for i in 0..self.ids.len() {
            let p = self.point(i);
            if p.pendant != pendant || (i > 0 && (p.axis != axis || p.arm == [0.; 3])) {
                return None;
            }
            let arm = Vec3::from(p.arm);
            let pos = Vec3::from(p.position);
            path.push(pos - root);
            spread = spread.max(root.distance(pos - arm));
            reach = reach.max(arm.length());
        }
        if spread > reach * 0.001 {
            return None;
        }
        let fit = profile::Profile::new(width, &path)?.fit(3)?;
        let mut rounding = 0f32;
        for (i, r) in fit.samples {
            let pos = if i == 0 || i + 1 == self.ids.len() {
                Vec3::from(self.point(i).position)
            } else {
                root + r
            };
            let arm = pos - root;
            rounding = rounding.max(arm.distance(r));
            spread = spread.max(root.distance(pos - arm));
            reach = reach.max(arm.length());
            let point = Point {
                position: pos.to_array(),
                arm: arm.to_array(),
                axis,
                pendant,
            };
            fitted.push((
                point,
                Vertex {
                    position: point.position,
                    ..self.vertex(i)
                },
            ));
        }
        let error = fit.error + rounding + self.motion.pivot_error(spread, reach, self.flutter);
        Some(error)
    }
}

// Replace a component once, at its first surviving triangle. Validate
// the previous cut, since an index simplifier may have reordered faces.
fn replace(
    previous: &[u32],
    owner: &[u32],
    ranges: &mut [Range<usize>],
    faces: &[[u32; 3]],
    first: u32,
    offset: u32,
) -> Option<Vec<u32>> {
    let mut indices = Vec::new();
    for &t in previous.as_chunks::<3>().0 {
        let [a, b, c] = t.map(|i| owner[i as usize]);
        if a != b || a != c {
            return None;
        }
        if a == u32::MAX {
            indices.extend(t);
        } else {
            let range = std::mem::take(&mut ranges[a as usize]);
            indices.extend(
                faces[range]
                    .as_flattened()
                    .iter()
                    .map(|&id| id - first + offset),
            );
        }
    }
    ranges.iter().all(Range::is_empty).then_some(indices)
}

fn append_packet(src: &mut Source, packet: &mut Hierarchy, degree: &[u32]) {
    let s = &mut packet.surface;
    if !s.map.iter().any(|&i| src.points[i as usize].arm != [0.; 3]) {
        return;
    }
    let fans = topology::Fans::new(&s.indices, packet.original);
    let first = src.points.len();
    let before = src.faces.len();
    let mut owner = vec![u32::MAX; packet.original];
    let mut seen = vec![u32::MAX; degree.len()];
    let mut ranges = Vec::new();
    let mut ids = Vec::new();
    let mut fitted = Vec::new();
    let mut error = 0f32;
    for root in 0..packet.original {
        if src.points[s.map[root] as usize].arm != [0.; 3] || owner[root] != u32::MAX {
            continue;
        }
        let Some(w) = fans.strip(root as u32, &mut ids, &mut seen, &s.map, degree) else {
            continue;
        };
        if ids.len() < 2 + 2 * w || ids.iter().any(|&i| owner[i as usize] != u32::MAX) {
            continue;
        }
        let blade = Blade {
            ids: &ids,
            surface: s,
            points: &src.points,
            motion: packet.motion,
            flutter: amplitudes(src.maximum)[1],
        };
        fitted.clear();
        let fit = if w == 2 {
            blade.narrow(&mut fitted)
        } else {
            blade.folded(w, &mut fitted)
        };
        let Some(bound) = fit.filter(|&e| e.is_finite() && e >= 0.) else {
            continue;
        };
        let base = src.points.len() as u32;
        let start = src.faces.len();
        if w == 2 {
            src.faces.push([base, base + 1, base + 2]);
        } else {
            topology::triangles(base, w, (fitted.len() - 2) / w, &mut src.faces);
        }
        for &id in &ids {
            owner[id as usize] = ranges.len() as u32;
        }
        ranges.push(start..src.faces.len());
        for &(point, v) in &fitted {
            s.map.push(src.points.len() as u32);
            src.points.push(point);
            s.vertices.push(v);
        }
        error = error.max(bound);
    }
    if ranges.is_empty() {
        return;
    }
    // The fit is measured against the original. It can have a smaller
    // error than a generic index reduction, especially for disjoint strips.
    // Keep finer levels for the unrelated components and discard dominated
    // cuts, without repeating either simplification on a simplified blade.
    error = error.max(f32::MIN_POSITIVE);
    let at = packet.levels.partition_point(|p| p.error < error);
    let prev = packet.levels[..at]
        .last()
        .map_or(&s.indices, |l| &l.indices);
    let cut = replace(
        prev,
        &owner,
        &mut ranges,
        &src.faces,
        first as u32,
        packet.original as u32,
    );
    if let Some(indices) = cut
        && error.is_finite()
        && indices.len() * 10 <= prev.len() * 9
        // When both cuts meet the same budget, keep the index-only cut
        // unless the new vertices actually buy a cheaper representation.
        && packet.levels.get(at).is_none_or(|p| {
            p.error != error || indices.len() * 10 <= p.indices.len() * 9
        })
        && src.points.len() <= 1 << 24
        && src.faces.len() <= (1 << 25) / 3
        && indices.len() <= tileink::scene3d::deform::Stream::MAX_VERTICES
    {
        packet.levels.retain(|p| {
            p.error < error || (p.error > error && p.indices.len() * 10 <= indices.len() * 9)
        });
        packet.levels.insert(at, PoseLevel { error, indices });
    } else {
        src.points.truncate(first);
        src.faces.truncate(before);
        s.map.truncate(packet.original);
        s.vertices.truncate(packet.original);
    }
}

pub(super) fn append(src: &mut Source, packets: &mut [Hierarchy]) {
    if !src.points.iter().any(|p| p.arm != [0.; 3]) {
        return;
    }
    let mut degree = vec![0; src.points.len()];
    for &i in src.faces.as_flattened() {
        degree[i as usize] += 1;
    }
    for packet in packets {
        append_packet(src, packet, &degree);
    }
}
