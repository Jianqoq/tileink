//! Fit isolated narrow blades about their original wind pivot. The new
//! triangle has the authored surface area. Never merge neighbouring blades
//! or move vertices used by a finer cut.
use super::{Hierarchy, Motion, Point, PoseLevel, Source, Vec3, Vertex, amplitudes};

struct Fit {
    points: [Point; 3],
    vertices: [Vertex; 3],
    error: f32,
}

// The complete strip has two pointed ends and pairs of edge vertices.
// A partial strip or a branch attachment must not acquire a free edge.
fn strip(tri: &[[u32; 3]], first: usize) -> usize {
    let base = tri[first][0];
    let mut n = 0;
    while let Some(t) = tri.get(first + n) {
        let i = base + n as u32;
        let expected = if n % 2 == 0 {
            [i, i + 1, i + 2]
        } else {
            [i, i + 2, i + 1]
        };
        if *t != expected {
            break;
        }
        n += 1;
    }
    n
}

fn fit(v: &[Vertex], ids: &[u32], src: &Source, degree: &[u32], motion: Motion) -> Option<Fit> {
    let last = ids.len() - 1;
    let at = |i: usize| src.points[ids[i] as usize];
    let root = Vec3::from(at(0).position);
    let point = |i: usize| Vec3::from(at(i).position) - root;
    let stem = point(last);
    let dir = stem.try_normalize()?;
    let axis = at(1).axis;
    if at(0).arm != [0.; 3] || Vec3::from(axis).try_normalize().is_none() {
        return None;
    }
    let mut oriented = Vec3::ZERO;
    let (mut area, mut radius, mut slack, mut reach) = (0f32, 0f32, 0f32, 0f32);
    let length = stem.length();
    for (i, &id) in ids.iter().enumerate() {
        let p = at(i);
        if degree[id as usize] != 1 + i.min(last - i).min(2) as u32
            || p.pendant != at(0).pendant
            || (i != 0 && p.axis != axis)
        {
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
    let mut vertices = [v[0], v[last - 2], v[last - 1]];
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
    let error = radius + half_width + motion.pivot_error(slack, reach, amplitudes(src.maximum)[1]);
    (error > 0. && error.is_finite()).then_some(Fit {
        points,
        vertices,
        error,
    })
}

pub(super) fn append(src: &mut Source, packets: &mut [Hierarchy], motion: Motion) {
    if !src.points.iter().any(|p| p.arm != [0.; 3]) {
        return;
    }
    let mut degree = vec![0u32; src.points.len()];
    for &id in src.faces.as_flattened() {
        degree[id as usize] += 1;
    }
    for packet in packets {
        let s = &mut packet.surface;
        let tri = s.indices.as_chunks::<3>().0;
        if tri.len() < 4 {
            continue;
        }
        let base = src.points.len();
        let before = src.faces.len();
        let mut cut = Vec::new();
        let mut error = 0f32;
        let (mut first, mut copied) = (0, 0);
        while first < tri.len() {
            let n = strip(tri, first);
            let start = tri[first][0] as usize;
            if n >= 4
                && n.is_multiple_of(2)
                && let Some(f) = fit(
                    &s.vertices[start..start + n + 2],
                    &s.map[start..start + n + 2],
                    src,
                    &degree,
                    motion,
                )
            {
                cut.extend_from_slice(&s.indices[copied..3 * first]);
                let point = src.points.len() as u32;
                let id = s.vertices.len() as u32;
                src.points.extend(f.points);
                src.faces.push([point, point + 1, point + 2]);
                s.map.extend([point, point + 1, point + 2]);
                s.vertices.extend(f.vertices);
                cut.extend([id, id + 1, id + 2]);
                first += n;
                copied = first * 3;
                error = error.max(f.error);
            } else {
                first += n.max(1);
            }
        }
        if copied == 0 {
            continue;
        }
        cut.extend_from_slice(&s.indices[copied..]);
        let previous = packet.levels.last();
        let count = previous.map_or(s.indices.len(), |l| l.indices.len());
        if cut.len() * 10 > count * 9
            || src.points.len() > 1 << 24
            || src.faces.len() > (1 << 25) / 3
            || cut.len() > tileink::scene3d::deform::Stream::MAX_VERTICES
        {
            src.points.truncate(base);
            src.faces.truncate(before);
            s.vertices.truncate(packet.original);
            s.map.truncate(packet.original);
            continue;
        }
        if let Some(prev) = previous {
            error = error.max(prev.error.next_up());
        }
        packet.levels.push(PoseLevel {
            error,
            indices: cut,
        });
    }
}
