//! Geometry for GPU ray queries.
//!
//! Build immutable triangles once per model
//! primitive. Only the instance hierarchy changes when rigid objects move.
//! The CPU intersection routines are test oracles only.
use super::{Light, Mat4, Material, NativeError, Vertex, Workflow, invalid};
use glam::Vec3;
#[cfg(test)]
use glam::Vec4;
pub(in crate::native::scene3d) mod gpu;
pub use gpu::Traversal;
pub use gpu::hybrid::{RayBudget, RayEffects, RayPreset, ReconstructionMode};
pub use gpu::path::{PathOptions, PathWorld};
#[cfg(test)]
mod path_tests;
#[cfg(test)]
mod tests;
#[derive(Clone, Copy)]
struct Bounds(Vec3, Vec3);
impl Bounds {
    fn union(self, b: Self) -> Self {
        Self(self.0.min(b.0), self.1.max(b.1))
    }
    #[cfg(test)]
    fn overlaps(self, o: Vec3, inv: Vec3, far: f32) -> bool {
        let a = (self.0 - o) * inv;
        let b = (self.1 - o) * inv;
        // Round slab exits outwards so a tangent candidate survives
        // independent multiply/add rounding in the triangle test.
        let exit = a.max(b).min_element().min(far);
        a.min(b).max_element().max(0.) <= exit + 8. * f32::EPSILON * exit.abs()
    }
    fn transform(self, world: Mat4) -> Self {
        let center = world.transform_point3((self.0 + self.1) * 0.5);
        let r = (self.1 - self.0) * 0.5;
        let extent =
            (world.x_axis.abs() * r.x + world.y_axis.abs() * r.y + world.z_axis.abs() * r.z)
                .truncate();
        Self(center - extent, center + extent)
    }
}
struct Node {
    bounds: Bounds,
    first: usize,
    end: usize,
    skip: usize,
}
struct Tree<T> {
    nodes: Vec<Node>,
    items: Vec<T>,
}
impl<T> Tree<T> {
    fn new(mut items: Vec<T>, bounds: impl Fn(&T) -> Bounds) -> Self {
        fn split<T>(
            items: &mut [T],
            start: usize,
            nodes: &mut Vec<Node>,
            bounds: &impl Fn(&T) -> Bounds,
        ) {
            let Some(b) = items.iter().map(bounds).reduce(Bounds::union) else {
                return;
            };
            let index = nodes.len();
            nodes.push(Node {
                bounds: b,
                first: start,
                end: start + items.len(),
                skip: 0,
            });
            if items.len() > 6 {
                let axis = (b.1 - b.0).max_position();
                let key = |item: &T| {
                    let p = bounds(item);
                    p.0[axis] + p.1[axis]
                };
                let mid = items.len() / 2;
                items.select_nth_unstable_by(mid, |x, y| key(x).total_cmp(&key(y)));
                let (a, b) = items.split_at_mut(mid);
                split(a, start, nodes, bounds);
                split(b, start + mid, nodes, bounds);
            }
            nodes[index].skip = nodes.len();
        }
        let mut nodes = Vec::new();
        split(&mut items, 0, &mut nodes, &bounds);
        Self { nodes, items }
    }
    #[cfg(test)]
    fn trace<'a, U>(
        &'a self,
        o: Vec3,
        d: Vec3,
        mut far: f32,
        any: bool,
        mut test: impl FnMut(&'a T, f32) -> Option<(f32, U)>,
    ) -> Option<(f32, U)> {
        let inv = Vec3::from_array(d.to_array().map(|x| {
            if x.abs() < 1e-20 {
                1e20f32.copysign(x)
            } else {
                x.recip()
            }
        }));
        let mut best = None;
        let mut i = 0;
        while let Some(n) = self.nodes.get(i) {
            if !n.bounds.overlaps(o, inv, far) {
                i = n.skip;
                continue;
            }
            i += 1;
            if n.skip != i {
                continue;
            }
            for item in &self.items[n.first..n.end] {
                if let Some(hit) = test(item, far) {
                    if any {
                        return Some(hit);
                    }
                    far = hit.0;
                    best = Some(hit);
                }
            }
        }
        best
    }
}
struct Triangle {
    face: u32,
    p: Vec3,
    u: Vec3,
    v: Vec3,
}
impl Triangle {
    fn bounds(&self) -> Bounds {
        let (a, b) = (self.p + self.u, self.p + self.v);
        Bounds(self.p.min(a).min(b), self.p.max(a).max(b))
    }
    #[cfg(test)]
    fn intersect(&self, o: Vec3, d: Vec3, far: f32) -> Option<(f32, Vec3)> {
        let p = d.cross(self.v);
        let det = self.u.dot(p);
        if det.abs() < 1e-20 {
            return None;
        }
        let t = o - self.p;
        let u = t.dot(p) / det;
        let q = t.cross(self.u);
        let v = d.dot(q) / det;
        // Same bounded round-off allowance as the GPU shared-edge test.
        let scale = (t.abs().dot(p.abs()) + d.abs().dot(q.abs())) / det.abs();
        let eps = 4. * f32::EPSILON * (1. + scale.min(4.));
        if u < -eps || v < -eps || u + v > 1. + eps {
            return None;
        }
        let hit = self.v.dot(q) / det;
        (hit > 0. && hit < far).then(|| (hit, self.u.cross(self.v)))
    }
}
mod shading;
pub struct Mesh(
    std::sync::Arc<Tree<Triangle>>,
    u64,
    Option<shading::Shading>,
    u64,
);
mod pose;
mod refit;
pub use pose::{GpuPose, PoseSource};
fn next_mesh_id() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}
impl Mesh {
    /// # Errors
    /// Rejects incomplete faces, invalid indices or non-finite geometry.
    pub fn build(vertices: &[Vertex], indices: &[u32]) -> Result<Self, NativeError> {
        Self::build_inner(vertices, indices, None, false)
    }
    /// Retain smooth normals and the first UV set for textured camera paths.
    /// # Errors
    /// Rejects invalid indices, positions, normals and texture coordinates.
    pub fn build_shaded(vertices: &[Vertex], indices: &[u32]) -> Result<Self, NativeError> {
        Self::build_inner(
            vertices,
            indices,
            Some(shading::Shading::build(vertices, indices, None)?),
            false,
        )
    }
    /// Preserve all four UV sets, active vertex colour and authored tangents.
    /// # Errors
    /// Rejects invalid meshes or mismatched, non-finite attributes.
    pub fn build_with_attributes(
        vertices: &[Vertex],
        indices: &[u32],
        attributes: &[super::Attributes],
    ) -> Result<Self, NativeError> {
        Self::build_inner(
            vertices,
            indices,
            Some(shading::Shading::build(
                vertices,
                indices,
                Some(attributes),
            )?),
            false,
        )
    }
    fn build_inner(
        vertices: &[Vertex],
        indices: &[u32],
        attrs: Option<shading::Shading>,
        dynamic: bool,
    ) -> Result<Self, NativeError> {
        let (faces, rest) = indices.as_chunks::<3>();
        if !rest.is_empty() {
            return Err(invalid("incomplete ray triangle"));
        }
        let mut tris = Vec::with_capacity(faces.len());
        for (face, &[a, b, c]) in faces.iter().enumerate() {
            let at = |i: u32| {
                vertices
                    .get(i as usize)
                    .map(|v| Vec3::from(v.position))
                    .ok_or_else(|| invalid("invalid ray index"))
            };
            let p = at(a)?;
            let (u, v) = (at(b)? - p, at(c)? - p);
            if !p.is_finite() || !u.is_finite() || !v.is_finite() {
                return Err(invalid("nonfinite ray geometry"));
            }
            if dynamic || u.cross(v).length_squared() > 0. {
                tris.push(Triangle {
                    face: face as u32,
                    p,
                    u,
                    v,
                });
            }
        }
        let id = next_mesh_id();
        Ok(Self(
            Tree::new(tris, Triangle::bounds).into(),
            id,
            attrs,
            id,
        ))
    }
}
pub struct Instance<'a> {
    motion_id: u64,
    mesh: &'a Mesh,
    pose: Option<&'a GpuPose>,
    inverse: Mat4,
    bounds: Bounds,
    material: &'a Material,
}
impl<'a> Instance<'a> {
    /// Opaque transport uses material factors. Per-texel cutouts and
    /// transmissive surfaces require a different hit shader.
    #[must_use]
    pub fn new(mesh: &'a Mesh, world: Mat4, mat: &'a Material) -> Option<Self> {
        if !mat.opaque_rays() {
            return None;
        }
        Self::optical(mesh, world, mat)
    }
    /// Stable, unique identity of a moving rigid primitive across camera frames.
    /// Zero keeps the conservative reset when an untracked transform changes.
    #[must_use]
    pub const fn with_motion_id(mut self, id: u64) -> Self {
        self.motion_id = id;
        self
    }
    /// Keep transmissive surfaces when the integrator can follow them.
    /// Cutouts use the constant alpha factor. Blended layers are excluded.
    #[must_use]
    pub fn optical(mesh: &'a Mesh, world: Mat4, mat: &'a Material) -> Option<Self> {
        if mat.blend || mat.cutoff.is_some_and(|v| mat.color[3] < v) || world.determinant() == 0. {
            return None;
        }
        let bounds = mesh.0.nodes.first()?.bounds.transform(world);
        let inverse = world.inverse();
        (inverse.is_finite() && bounds.0.is_finite() && bounds.1.is_finite()).then_some(Self {
            motion_id: 0,
            mesh,
            pose: None,
            inverse,
            bounds,
            material: mat,
        })
    }
}
pub struct Scene<'a>(Tree<Instance<'a>>);
#[cfg(test)]
struct Hit<'a> {
    t: f32,
    normal: Vec3,
    material: &'a Material,
}
impl<'a> Scene<'a> {
    #[must_use]
    pub fn new(objects: Vec<Instance<'a>>) -> Self {
        Self(Tree::new(objects, |s| s.bounds))
    }
    #[must_use]
    pub fn bounds(&self) -> Option<(Vec3, Vec3)> {
        self.0.nodes.first().map(|n| (n.bounds.0, n.bounds.1))
    }
}
#[cfg(test)]
impl<'a> Scene<'a> {
    fn trace(&self, o: Vec3, d: Vec3, far: f32, any: bool) -> Option<Hit<'a>> {
        let (t, (normal, material)) = self.0.trace(o, d, far, any, |s, limit| {
            let local = s.inverse.transform_point3(o);
            // Keep the transformed direction unnormalized. The resulting
            // ray parameter is measured in the caller's world-space units.
            let ray = s.inverse.transform_vector3(d);
            let (t, n) = s.mesh.0.trace(local, ray, limit, any, |tri, z| {
                tri.intersect(local, ray, z)
            })?;
            let n = s.inverse.transpose().transform_vector3(n);
            Some((t, (n, s.material)))
        })?;
        let normal = if normal.dot(d) > 0. { -normal } else { normal }.normalize_or_zero();
        Some(Hit {
            t,
            normal,
            material,
        })
    }
    #[must_use]
    fn hit(&self, o: Vec3, d: Vec3, far: f32) -> Option<Hit<'a>> {
        self.trace(o, d, far, false)
    }
    #[must_use]
    fn blocked(&self, o: Vec3, d: Vec3, far: f32) -> bool {
        self.trace(o, d, far, true).is_some()
    }
}
