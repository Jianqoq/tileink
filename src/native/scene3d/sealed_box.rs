//! A certificate for an axis-aligned, closed box in the original triangle order.
use super::Vertex;

pub(super) fn faces(
    vertices: &[Vertex],
    indices: &[u32],
    [low, high]: [[f32; 3]; 2],
) -> Option<[u16; 6]> {
    if indices.len() != 36 || (0..3).any(|axis| low[axis] >= high[axis]) {
        return None;
    }
    let mut masks = [0u16; 6];
    let mut first_corners = [0u8; 6];
    for (triangle, indices) in indices.as_chunks::<3>().0.iter().enumerate() {
        let mut corners = [0u32; 3];
        for (corner, &index) in corners.iter_mut().zip(indices) {
            let point = vertices[index as usize].position;
            for axis in 0..3 {
                if point[axis] == high[axis] {
                    *corner |= 1 << axis;
                } else if point[axis] != low[axis] {
                    return None;
                }
            }
        }
        let [a, b, c] = corners;
        let variation = (a ^ b) | (a ^ c);
        if a == b || a == c || b == c || variation.count_ones() != 2 {
            return None;
        }
        let axis = (7 ^ variation).trailing_zeros() as usize;
        let face = 2 * axis + ((a >> axis) & 1) as usize;
        let bits = (1 << a) | (1 << b) | (1 << c);
        match masks[face].count_ones() {
            0 => first_corners[face] = bits,
            1 => {
                // Two triangles tile the whole rectangle when they share
                // just its diagonal. Duplicated corner positions are fine.
                let mut shared = first_corners[face] & bits;
                if shared.count_ones() != 2 {
                    return None;
                }
                let first = shared.trailing_zeros();
                shared &= shared - 1;
                if (first ^ shared.trailing_zeros()) != variation {
                    return None;
                }
            }
            _ => return None,
        }
        masks[face] |= 1 << triangle;
    }
    masks
        .iter()
        .all(|mask| mask.count_ones() == 2)
        .then_some(masks)
}

#[test]
fn sealed_receiver_rejects_missing_and_overlapping_box_faces() {
    let vertices: [Vertex; 8] = std::array::from_fn(|corner| Vertex {
        position: std::array::from_fn(|axis| ((corner >> axis) & 1) as f32),
        normal: [0.; 3],
        uv: [0.; 2],
    });
    let indices = [
        0, 2, 6, 0, 6, 4, 1, 3, 7, 1, 7, 5, 0, 1, 5, 0, 5, 4, 2, 3, 7, 2, 7, 6, 0, 1, 3, 0, 3, 2,
        4, 5, 7, 4, 7, 6,
    ];
    let bounds = [[0.; 3], [1.; 3]];
    let corners: Vec<_> = indices.iter().map(|&i| vertices[i as usize]).collect();
    let split_indices: Vec<_> = (0..36).collect();
    let expected = Some([3, 12, 48, 192, 768, 3072]);
    assert_eq!(faces(&vertices, &indices, bounds), expected);
    assert_eq!(faces(&corners, &split_indices, bounds), expected);
    assert_eq!(faces(&vertices, &indices[3..], bounds), None);
    let mut overlap = indices;
    overlap[3..6].copy_from_slice(&[0, 2, 4]);
    assert_eq!(faces(&vertices, &overlap, bounds), None);
}
