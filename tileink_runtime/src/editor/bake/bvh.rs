//! Median-split BVH for the static bake. Cast an exact two-sided ray against
//! the visible triangle soup. Skip transparent receivers and degenerate faces.
use glam::Vec3;
pub(super) struct Triangle {
    pub p: Vec3,
    pub u: Vec3,
    pub v: Vec3,
    pub normal: Vec3,
    pub diffuse: Vec3,
    pub emission: Vec3,
}
struct Node {
    lo: Vec3,
    hi: Vec3,
    first: usize,
    end: usize,
    skip: usize,
}
pub(super) struct Bvh {
    nodes: Vec<Node>,
    tris: Vec<Triangle>,
}
impl Bvh {
    pub fn build(mut tris: Vec<Triangle>) -> Self {
        fn split(tris: &mut [Triangle], start: usize, nodes: &mut Vec<Node>) {
            let index = nodes.len();
            let mut lo = Vec3::splat(f32::INFINITY);
            let mut hi = -lo;
            for t in tris.iter() {
                lo = lo.min(t.p).min(t.p + t.u).min(t.p + t.v);
                hi = hi.max(t.p).max(t.p + t.u).max(t.p + t.v);
            }
            nodes.push(Node {
                lo,
                hi,
                first: start,
                end: start + tris.len(),
                skip: 0,
            });
            if tris.len() > 6 {
                let axis = (hi - lo).max_position();
                let mid = tris.len() / 2;
                let key = |t: &Triangle| t.p[axis] + (t.u[axis] + t.v[axis]) / 3.;
                tris.select_nth_unstable_by(mid, |a, b| key(a).total_cmp(&key(b)));
                let (a, b) = tris.split_at_mut(mid);
                split(a, start, nodes);
                split(b, start + mid, nodes);
            }
            nodes[index].skip = nodes.len();
        }
        let mut nodes = Vec::new();
        split(&mut tris, 0, &mut nodes);
        Self { nodes, tris }
    }
    pub fn bounds(&self) -> (Vec3, Vec3) {
        (self.nodes[0].lo, self.nodes[0].hi)
    }
    pub fn trace(
        &self,
        o: Vec3,
        d: Vec3,
        mut distance: f32,
        any: bool,
    ) -> Option<(&Triangle, f32)> {
        let inv = Vec3::from_array(d.to_array().map(|v| {
            if v.abs() < 1e-20 {
                1e20f32.copysign(v)
            } else {
                v.recip()
            }
        }));
        let mut best = None;
        let mut i = 0;
        while let Some(n) = self.nodes.get(i) {
            let a = (n.lo - o) * inv;
            let b = (n.hi - o) * inv;
            if a.min(b).max_element().max(0.) > b.max(a).min_element().min(distance) {
                i = n.skip;
                continue;
            }
            i += 1;
            if n.skip != i {
                continue;
            }
            for tri in &self.tris[n.first..n.end] {
                let p = d.cross(tri.v);
                let det = tri.u.dot(p);
                if det.abs() < 1e-20 {
                    continue;
                }
                let t = o - tri.p;
                let u = t.dot(p) / det;
                if !(0. ..=1.).contains(&u) {
                    continue;
                }
                let q = t.cross(tri.u);
                let v = d.dot(q) / det;
                if v < 0. || u + v > 1. {
                    continue;
                }
                let hit = tri.v.dot(q) / det;
                if hit > 0. && hit < distance {
                    if any {
                        return Some((tri, hit));
                    }
                    best = Some(tri);
                    distance = hit;
                }
            }
        }
        best.map(|t| (t, distance))
    }
}
#[test]
fn nearest_parallel_and_bounded_shadow_rays() {
    let tris = (0..16)
        .map(|z| Triangle {
            p: Vec3::Z * z as f32,
            u: Vec3::X,
            v: Vec3::Y,
            normal: Vec3::Z,
            diffuse: Vec3::ONE,
            emission: Vec3::ZERO,
        })
        .collect();
    let bvh = Bvh::build(tris);
    let origin = Vec3::new(0.2, 0.4, 20.);
    assert_eq!(bvh.trace(origin, -Vec3::Z, 100., false).unwrap().1, 5.);
    assert!(bvh.trace(origin, Vec3::Y, 100., false).is_none());
    assert!(bvh.trace(origin, -Vec3::Z, 4.99, true).is_none());
    assert!(bvh.trace(origin, -Vec3::Z, 5.01, true).is_some());
}
