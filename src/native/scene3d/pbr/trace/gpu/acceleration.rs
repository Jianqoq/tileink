use super::*;
use crate::native::runtime::ray::{Acceleration, Build, Placement};

/// Select the triangle traversal implementation independently of the integrator.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Traversal {
    /// Prefer hardware, retaining the compute fallback on other devices.
    #[default]
    Auto,
    Compute,
    /// Fail explicitly when native inline ray queries are unavailable.
    Hardware,
}
impl NativeContext {
    /// True only when inline ray queries are enabled on this logical device.
    #[must_use]
    pub fn supports_ray_queries(&self) -> bool {
        self.adapter.ray_queries()
    }
}
impl Traversal {
    pub(in crate::native::scene3d::pbr::trace) fn resolve(
        self,
        ctx: &NativeContext,
    ) -> Result<bool, NativeError> {
        if self == Self::Compute {
            return Ok(false);
        }
        let supported = ctx.supports_ray_queries();
        if !supported && self == Self::Hardware {
            return Err(invalid("hardware ray queries unavailable"));
        }
        Ok(supported)
    }
}
pub(super) enum Index {
    Compute(Buffer),
    Native(Acceleration),
}
#[test]
fn acceleration_is_not_a_readback_buffer() -> Result<(), NativeError> {
    let ctx = crate::native::scene3d::lifetime_tests::context()?;
    if !ctx.supports_ray_queries() {
        return Ok(());
    }
    let mesh = super::super::tests::quad();
    let mat = Material::default();
    let scene = Scene::new(vec![Instance::new(&mesh, Mat4::IDENTITY, &mat).unwrap()]);
    let map = build(&ctx, &[&mesh], &scene)?;
    let mut batch = NativeShaderBatch::new(&ctx);
    let id = batch.batch.acceleration(&map);
    assert!(batch.batch.readback(id).is_err());
    Ok(())
}
#[cfg(test)]
pub(super) fn build(
    ctx: &NativeContext,
    meshes: &[&Mesh],
    scene: &Scene<'_>,
) -> Result<Acceleration, NativeError> {
    build_with(ctx, meshes, scene, None, &[])
}

pub(super) fn build_with(
    ctx: &NativeContext,
    meshes: &[&Mesh],
    scene: &Scene<'_>,
    reuse: Option<Acceleration>,
    poses: &[Option<&GpuPose>],
) -> Result<Acceleration, NativeError> {
    let mut vertices = Vec::new();
    let mut ranges = Vec::new();
    let mut posed = Vec::new();
    if reuse.is_none() || !poses.is_empty() {
        for (i, mesh) in meshes.iter().enumerate() {
            let pose = poses.get(i).copied().flatten();
            let count =
                u32::try_from(mesh.0.items.len() * 3).map_err(|_| invalid("ray vertex count"))?;
            if pose.is_some() || reuse.is_some() {
                ranges.push(0..count);
            } else {
                let begin =
                    u32::try_from(vertices.len()).map_err(|_| invalid("ray vertex offset"))?;
                for t in &mesh.0.items {
                    vertices.extend([t.p, t.p + t.u, t.p + t.v].map(|v| v.to_array()));
                }
                ranges.push(
                    begin
                        ..begin
                            .checked_add(count)
                            .ok_or_else(|| invalid("ray vertex range"))?,
                );
            }
            posed.push(pose.map(|p| p.vertices.clone()));
        }
    }
    let mut instances = Vec::with_capacity(scene.0.items.len());
    for item in &scene.0.items {
        let mesh = meshes
            .binary_search_by_key(&item.mesh.1, |m| m.1)
            .map_err(|_| invalid("missing triangle range"))?;
        let transform = item.inverse.inverse();
        instances.push(Placement {
            mesh,
            transform: std::array::from_fn(|i| transform.row(i).to_array()),
        });
    }
    ctx.adapter
        .acceleration(&Build {
            reuse,
            posed,
            vertices,
            meshes: ranges,
            instances,
        })
        .map_err(NativeError::Recording)
}
