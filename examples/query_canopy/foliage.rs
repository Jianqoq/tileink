use tileink::scene3d::{
    Vertex,
    deform::{Influence, MorphDelta},
};
pub fn build() -> (Vec<Vertex>, Vec<u32>, Vec<Influence>, Vec<MorphDelta>) {
    let mut vertices = vec![];
    let mut indices = vec![];
    let mut skin = vec![];
    let mut deltas = vec![];
    for k in 0..64u32 {
        let a = k as f32 * 2.399_963_1;
        let (y, x) = a.sin_cos();
        let r = 0.31 * (k as f32 / 64.).sqrt();
        for (u, v) in [(0., 0.), (0.4, 1.), (1., 0.), (0.4, -1.)] {
            let l = r + u * 0.14;
            vertices.push(Vertex {
                position: [
                    l * x - v * y * 0.046,
                    l * y + v * x * 0.046,
                    k as f32 / 128.,
                ],
                normal: [0., 0., 1.],
                uv: [u, v * 0.5 + 0.5],
            });
            skin.push(Influence {
                joints: [0, 1, 0, 0],
                weights: [1. - u, u, 0., 0.],
            });
            deltas.push(MorphDelta {
                position: [0., 0.02, 0.],
                ..Default::default()
            });
        }
        indices.extend([0, 1, 2, 2, 3, 0].map(|i| 4 * k + i));
    }
    (vertices, indices, skin, deltas)
}
