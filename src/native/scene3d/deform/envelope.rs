//! Conservative instance boxes for CPU broad phase only. GPU ray queries
//! read the exact posed triangle stream, including collapsed bind faces.
use super::{MorphDelta, Pose, Vertex};
use glam::{Mat3, Mat4, Vec3};

pub(super) struct Envelope {
    bind: [Vec3; 2],
    targets: Vec<[Vec3; 2]>,
}
impl Envelope {
    pub fn new(vertices: &[Vertex], deltas: &[MorphDelta]) -> Self {
        fn extent(points: impl Iterator<Item = [f32; 3]>) -> [Vec3; 2] {
            points.map(Vec3::from).fold(
                [Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)],
                |[lo, hi], p| [lo.min(p), hi.max(p)],
            )
        }
        Self {
            bind: extent(vertices.iter().map(|v| v.position)),
            targets: deltas
                .chunks(vertices.len())
                .map(|t| extent(t.iter().map(|v| v.position)))
                .collect(),
        }
    }
    pub fn posed(&self, p: &Pose) -> [Vec3; 2] {
        let [mut a, mut b] = self.bind;
        for (&[lo, hi], &w) in self.targets.iter().zip(&p.weights) {
            a += (lo * w).min(hi * w);
            b += (lo * w).max(hi * w);
        }
        let center = (a + b) * 0.5;
        let half = (b - a) * 0.5;
        // Normalized non-negative weights stay inside the joint union.
        for (i, m) in p.joints.iter().enumerate() {
            let joint =
                p.inverse_mesh * *m * p.inverse_bind.get(i).copied().unwrap_or(Mat4::IDENTITY);
            let c = joint.transform_point3(center);
            let h = Mat3::from_mat4(joint).abs() * half;
            a = a.min(c - h);
            b = b.max(c + h);
        }
        [a, b]
    }
}
