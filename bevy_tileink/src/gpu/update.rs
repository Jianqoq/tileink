//! Build replacement resources before swapping any live buffers. Meshes are
//! immutable, and one atlas contains all images and their two mip chains.
use super::{Geometry, Gpu, Model, Primitive, Result, Vec3, pbr};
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
    a.indices == b.indices
        && bytes(&a.vertices) == bytes(&b.vertices)
        && bytes(&a.attributes) == bytes(&b.attributes)
        && a.colors == b.colors
}
pub(super) fn bounds(model: &Model) -> Vec<Option<(Vec3, Vec3)>> {
    model
        .nodes
        .iter()
        .map(|node| {
            let mut min = Vec3::splat(f32::INFINITY);
            let mut max = -min;
            for p in &model.primitives[node.primitives.clone()] {
                for &i in &p.indices {
                    let v = Vec3::from(p.vertices[i as usize].position);
                    min = min.min(v);
                    max = max.max(v);
                }
            }
            min.is_finite()
                .then_some(((min + max) * 0.5, (max - min) * 0.5))
        })
        .collect()
}
impl Gpu {
    pub fn refresh(&mut self, old: &Model, next: &Model) -> Result<UploadPlan> {
        let plan = UploadPlan::between(old, next);
        self.apply(next, &plan)?;
        Ok(plan)
    }
    /// Mounting a source leaves the complete existing prefix unchanged.
    pub fn append(&mut self, model: &Model, old_images: usize) -> Result<()> {
        self.apply(
            model,
            &UploadPlan {
                meshes: (self.meshes.len()..model.primitives.len()).collect(),
                atlas: old_images != model.images.len(),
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
            let (atlas, receipt) = pbr::Atlas::upload(
                &self.ctx,
                model
                    .images
                    .iter()
                    .map(|im| ([im.width(), im.height()], im.as_raw().as_slice())),
            )?;
            self.pending.push_back(vec![receipt]);
            self.atlas = atlas;
        }
        self.meshes.truncate(model.primitives.len());
        for (id, mesh) in changes {
            if id == self.meshes.len() {
                self.meshes.push(mesh)
            } else {
                self.meshes[id] = mesh
            }
        }
        self.local_bounds = local;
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
    next.images.push(image::RgbaImage::new(2, 2));
    assert!(UploadPlan::between(&model, &next).replaces_atlas());
    next.primitives.push(model.primitives[0].clone());
    assert_eq!(UploadPlan::between(&model, &next).mesh_count(), 2);
}
