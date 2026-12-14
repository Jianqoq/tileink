//! Resolve every visible object against its owning model. Local texture and
//! material indices from different resident pages can both start at zero.
use super::*;
use bevy_tileink::asset::MaterialImage;
use std::collections::HashMap;

impl Bake {
    fn models(&self) -> impl Iterator<Item = &SharedModel> {
        std::iter::once(&self.model).chain(self.segments.iter())
    }
    pub(super) fn images(&self) -> impl Iterator<Item = &MaterialImage> {
        self.models().flat_map(|m| &m.images)
    }

    fn materials(&self) -> Result<Vec<Vec<tileink::scene3d::pbr::Material>>> {
        let mut base = 0;
        self.models()
            .map(|m| {
                let mut materials = m.materials.clone();
                for map in materials
                    .iter_mut()
                    .flat_map(|m| m.maps.iter_mut().flatten())
                {
                    ensure!(
                        map.image < m.images.len(),
                        "missing image in snapshot material"
                    );
                    map.image += base;
                }
                base += m.images.len();
                Ok(materials)
            })
            .collect()
    }

    pub(super) fn with_geometry<T>(
        &self,
        ctx: &NativeContext,
        shaded: bool,
        render: impl FnOnce(&trace::Scene<'_>) -> Result<T>,
    ) -> Result<T> {
        let materials = self.materials()?;
        let mut cache = HashMap::new();
        let mut meshes = Vec::new();
        let mut draws = Vec::new();
        let mut triangles = 0;
        for object in self.instances.iter().filter(|i| i.visible) {
            let (model, page, variant) = if let Some(i) = object.segment {
                (
                    self.segments
                        .get(i)
                        .ok_or_else(|| anyhow::anyhow!("missing resident model"))?,
                    i + 1,
                    None,
                )
            } else {
                (&self.model, 0, self.variant)
            };
            let node = model
                .nodes
                .get(object.source)
                .ok_or_else(|| anyhow::anyhow!("missing snapshot node"))?;
            for index in node.primitives.clone() {
                let primitive = model
                    .primitives
                    .get(index)
                    .ok_or_else(|| anyhow::anyhow!("missing snapshot primitive"))?;
                let local = object
                    .material
                    .unwrap_or_else(|| primitive.selected(variant));
                let material = materials[page]
                    .get(local)
                    .ok_or_else(|| anyhow::anyhow!("missing snapshot material"))?;
                let pose = self
                    .poses
                    .get(&object.motion_key)
                    .filter(|_| primitive.bind.is_some());
                let key = (page, index, pose.map(|_| object.motion_key));
                let id = match cache.entry(key) {
                    std::collections::hash_map::Entry::Occupied(e) => *e.get(),
                    std::collections::hash_map::Entry::Vacant(e) => {
                        triangles += primitive.indices.len() / 3;
                        ensure!(
                            triangles <= 4_000_000,
                            "simplify the bake geometry or split the scene"
                        );
                        let mesh = bevy_tileink::gpu::snapshot_mesh(
                            ctx,
                            primitive,
                            pose,
                            self.color_set,
                            shaded,
                        )
                        .map_err(|e| anyhow::anyhow!("snapshot mesh: {e}"))?;
                        meshes.push(mesh);
                        *e.insert(meshes.len() - 1)
                    }
                };
                draws.push((id, object.world, material));
            }
        }
        let place = if shaded {
            trace::Instance::optical
        } else {
            trace::Instance::new
        };
        let objects = draws
            .into_iter()
            .filter_map(|(id, world, m)| place(&meshes[id], world, m))
            .collect();
        render(&trace::Scene::new(objects))
    }
}

#[test]
fn snapshot_resolves_resident_placements_without_aliasing_the_primary_model() -> Result<()> {
    let mut job = Studio::default().prepare_bake();
    let ctx = job.device()?;
    let mut second = job.model.clone();
    second.materials[0].color = [1., 0., 0., 1.];
    job.segments = vec![second].into();
    let mut object = job.instances[0];
    object.segment = Some(0);
    object.material = Some(0);
    object.world = glam::Mat4::from_translation(Vec3::X * 500.);
    job.instances.push(object);
    let table = job.materials()?;
    assert_eq!(table[1][0].color, [1., 0., 0., 1.]);
    assert_ne!(table[0][0].color, table[1][0].color);
    let right = |job: &Bake| job.with_geometry(&ctx, true, |s| Ok(s.bounds().unwrap().1.x));
    assert!(right(&job)? > 450.);
    job.instances.last_mut().unwrap().visible = false;
    assert!(right(&job)? < 450.);
    job.instances.last_mut().unwrap().visible = true;
    job.segments = Default::default();
    assert!(right(&job).is_err());
    Ok(())
}
