//! Build replacement resources before swapping any live buffers. Meshes are
//! immutable. A change to texture assignments can also invalidate sparse pages.
use super::{Geometry, Gpu, Model, Primitive, Result, Vec3};
#[derive(Debug, PartialEq, Eq)]
pub struct UploadPlan {
    meshes: Vec<usize>,
    atlas: bool,
}
impl UploadPlan {
    pub fn mesh_count(&self) -> usize {
        self.meshes.len()
    }
    pub fn replaces_atlas(&self) -> bool {
        self.atlas
    }
    pub fn between(old: &Model, next: &Model) -> Self {
        let meshes = next
            .primitives
            .iter()
            .enumerate()
            .filter_map(|(i, p)| {
                old.primitives
                    .get(i)
                    .is_none_or(|old| !same_geometry(old, p))
                    .then_some(i)
            })
            .collect();
        Self {
            meshes,
            atlas: old.images != next.images,
        }
    }
}
fn same_geometry(a: &Primitive, b: &Primitive) -> bool {
    fn bytes<T: bytemuck::Pod>(data: &[T]) -> &[u8] {
        bytemuck::cast_slice(data)
    }
    a.bind.as_deref().map(std::ptr::from_ref) == b.bind.as_deref().map(std::ptr::from_ref)
        && a.indices == b.indices
        && bytes(&a.vertices) == bytes(&b.vertices)
        && bytes(&a.attributes) == bytes(&b.attributes)
        && a.colors == b.colors
}
pub(super) struct Extent {
    pub center: Vec3,
    pub half: Vec3,
    pub morph: Vec<(Vec3, Vec3)>,
}
impl Extent {
    /// All observers, including the animation scheduler, must see the same
    /// conservative envelope. Negative weights swap the displacement extrema.
    pub fn posed(
        &self,
        pose: Option<&tileink::scene3d::deform::Pose>,
        world: glam::Mat4,
    ) -> (Vec3, Vec3) {
        let (mut center, mut half) = (self.center, self.half);
        if let Some(p) = pose {
            for (&w, &(lo, hi)) in p.weights.iter().zip(&self.morph) {
                center += (lo + hi) * (0.5 * w);
                half += (hi - lo) * (0.5 * w.abs());
            }
        }
        let transform = |m: glam::Mat4| {
            (
                m.transform_point3(center),
                glam::Mat3::from_mat4(m).abs() * half,
            )
        };
        let (c, h) = transform(world);
        let (mut min, mut max) = (c - h, c + h);
        if let Some(p) = pose {
            for (i, &joint) in p.joints.iter().enumerate() {
                let bind = p
                    .inverse_bind
                    .get(i)
                    .copied()
                    .unwrap_or(glam::Mat4::IDENTITY);
                let (c, h) = transform(joint * bind);
                min = min.min(c - h);
                max = max.max(c + h);
            }
        }
        ((min + max) * 0.5, (max - min) * 0.5)
    }
}
pub(super) fn bounds(model: &Model) -> Vec<Option<Extent>> {
    model
        .nodes
        .iter()
        .map(|node| {
            let mut min = Vec3::splat(f32::INFINITY);
            let mut max = -min;
            let mut morph: Vec<(Vec3, Vec3)> = vec![];
            for p in &model.primitives[node.primitives.clone()] {
                let mut target_count = 0;
                if let Some(targets) = p.bind.as_ref().and_then(|m| m.morph_targets()) {
                    for (i, target) in targets.chunks(p.vertices.len()).enumerate() {
                        if i == morph.len() {
                            // Only a primitive missing this target contributes
                            // zero. A uniform displacement translates a box.
                            morph.push(if min.is_finite() {
                                (Vec3::ZERO, Vec3::ZERO)
                            } else {
                                (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY))
                            })
                        }
                        target_count = i + 1;
                        let (lo, hi) = &mut morph[i];
                        for d in target {
                            *lo = lo.min(d.position);
                            *hi = hi.max(d.position);
                        }
                    }
                }
                for (lo, hi) in &mut morph[target_count..] {
                    *lo = lo.min(Vec3::ZERO);
                    *hi = hi.max(Vec3::ZERO);
                }
                for &i in &p.indices {
                    let v = Vec3::from(p.vertices[i as usize].position);
                    min = min.min(v);
                    max = max.max(v);
                }
            }
            min.is_finite().then_some(Extent {
                center: (min + max) * 0.5,
                half: (max - min) * 0.5,
                morph,
            })
        })
        .collect()
}
impl Gpu {
    pub fn refresh(&mut self, old: &Model, next: &Model) -> Result<UploadPlan> {
        let mut plan = UploadPlan::between(old, next);
        plan.atlas |= !self.atlas.covers(&next.materials);
        self.apply(next, &plan)?;
        Ok(plan)
    }
    /// Mounting a source leaves the complete existing prefix unchanged.
    pub fn append(&mut self, model: &Model, old_images: usize) -> Result<()> {
        self.apply(
            model,
            &UploadPlan {
                meshes: (self.meshes.len()..model.primitives.len()).collect(),
                atlas: old_images != model.images.len() || !self.atlas.covers(&model.materials),
            },
        )
    }
    fn apply(&mut self, model: &Model, plan: &UploadPlan) -> Result<()> {
        let changes = plan
            .meshes
            .iter()
            .map(|&i| {
                Ok((
                    i,
                    Geometry::new(&self.ctx, &model.primitives[i], self.color_set)?,
                ))
            })
            .collect::<Result<Vec<_>>>()?;
        let local = bounds(model);
        if !changes.is_empty() || plan.atlas || model.primitives.len() != self.meshes.len() {
            self.retire(true)?;
        }
        if plan.atlas {
            let (atlas, receipt) = crate::asset::texture::upload(&self.ctx, model)?;
            self.pending
                .push_back(super::Pending::upload(vec![receipt]));
            self.atlas = atlas.into();
        }
        self.meshes.truncate(model.primitives.len());
        for (id, mesh) in changes {
            if id == self.meshes.len() {
                self.meshes.push(mesh.into())
            } else {
                self.meshes[id] = mesh.into()
            }
        }
        self.local_bounds = local.into();
        self.reset_history();
        Ok(())
    }
}

#[test]
fn only_changed_geometry_and_images_require_transfers() {
    let model = crate::sample();
    let mut next = model.clone();
    next.materials[0].metallic = 0.45;
    assert_eq!(UploadPlan::between(&model, &next).mesh_count(), 0);
    next.primitives[1].vertices[0].position[0] += 1.;
    let delta = UploadPlan::between(&model, &next);
    assert_eq!(delta.meshes, vec![1]);
    assert!(!delta.replaces_atlas());
    next.images.push(image::RgbaImage::new(2, 2).into());
    assert!(UploadPlan::between(&model, &next).replaces_atlas());
    next.primitives.push(model.primitives[0].clone());
    assert_eq!(UploadPlan::between(&model, &next).mesh_count(), 2);
}
