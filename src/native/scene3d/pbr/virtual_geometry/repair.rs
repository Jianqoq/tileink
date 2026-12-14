//! A normalized f32 collapse can turn an originally straight row into a
//! very thin reversed face. Prevent that face growing on the next level.
//! Flip only an interior diagonal. No vertex or live group boundary moves.
use super::Vertex;
use glam::DVec3;

fn position(vertices: &[Vertex], id: u32) -> DVec3 {
    glam::Vec3::from_array(vertices[id as usize].position).as_dvec3()
}

fn normal(vertices: &[Vertex], triangle: [u32; 3]) -> DVec3 {
    let [a, b, c] = triangle.map(|i| position(vertices, i));
    (b - a).cross(c - a)
}

/// Return the corner opposite the longest side if the altitude falls
/// within the rounding floor of positions normalized to the group extent.
fn unstable(vertices: &[Vertex], triangle: [u32; 3], limit: f64) -> Option<usize> {
    let [a, b, c] = triangle.map(|i| position(vertices, i));
    let lengths = [
        b.distance_squared(c),
        c.distance_squared(a),
        a.distance_squared(b),
    ];
    let mut k = usize::from(lengths[1] > lengths[0]);
    if lengths[2] > lengths[k] {
        k = 2;
    }
    ((b - a).cross(c - a).length_squared() <= limit * lengths[k]).then_some(k)
}

pub(super) fn stabilize(vertices: &[Vertex], indices: &mut [u32], extent: f32) -> bool {
    let limit = (f64::from(extent) * f64::from(f32::EPSILON) * 4.).powi(2);
    let triangles = indices.as_chunks_mut::<3>().0;
    for i in 0..triangles.len() {
        let Some(k) = unstable(vertices, triangles[i], limit) else {
            continue;
        };
        let [a, b, c] = triangles[i];
        let (a, b, c) = match k {
            0 => (c, a, b),
            1 => (a, b, c),
            _ => (b, c, a),
        };
        // ABC is nearly collinear with B between A and C. Across CA
        // there must be exactly one triangle with the reverse edge AC.
        let mut neighbor = None;
        for (j, &tri) in triangles.iter().enumerate() {
            if j == i || !tri.contains(&a) || !tri.contains(&c) {
                continue;
            }
            if neighbor.is_some() {
                return false;
            }
            let Some(corner) = (0..3).find(|&n| tri[n] == a && tri[(n + 1) % 3] == c) else {
                return false;
            };
            neighbor = Some((j, tri[(corner + 2) % 3]));
        }
        let Some((j, d)) = neighbor else {
            return false;
        };
        if b == d || triangles.iter().any(|t| t.contains(&b) && t.contains(&d)) {
            return false;
        }
        let reference = normal(vertices, triangles[j]);
        let pair = [[a, b, d], [b, c, d]];
        if pair.iter().any(|&t| {
            unstable(vertices, t, limit).is_some() || normal(vertices, t).dot(reference) <= 0.
        }) {
            return false;
        }
        triangles[i] = pair[0];
        triangles[j] = pair[1];
    }
    true
}

#[test]
fn diagonal_flip_preserves_boundary_and_refuses_an_open_edge() {
    let v = [[0., 0., 0.], [1., 1e-8, 0.], [2., 0., 0.], [0., 1., 0.]].map(|position| Vertex {
        position,
        normal: [0., 0., 1.],
        uv: [0.; 2],
    });
    let mut indices = [0, 1, 2, 0, 2, 3];
    assert!(stabilize(&v, &mut indices, 2.));
    assert_eq!(indices, [0, 1, 3, 1, 2, 3]);
    assert!(!stabilize(&v, &mut [0, 1, 2], 2.));
    assert!(!stabilize(&v, &mut [0, 1, 2, 0, 2, 3, 1, 3, 0], 2.));
}
