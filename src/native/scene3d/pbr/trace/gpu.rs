//! GPU ray queries share immutable triangle hierarchies between frames.
//! Rigid placement and lighting changes only update instance data.
use super::*;
use crate::native::runtime::buffer::Buffer;
use crate::{
    NativeContext, NativeShaderBatch, NativeShaderResource, NativeSubmission, NativeTexture,
    ShaderPipeline, ShaderTextureFormat as F,
};
mod acceleration;
pub(in crate::native::scene3d) mod path;
use acceleration::Index;
pub use acceleration::Traversal;
pub(in crate::native::scene3d) mod hybrid;
type Word = [f32; 4];
#[derive(Clone, Copy)]
enum Transport<'a> {
    Diffuse,
    Optical(Option<&'a crate::scene3d::pbr::Atlas>),
}
struct Geometry {
    ids: Vec<u64>,
    starts: Vec<u32>,
    // A changed CPU mesh can never alias a GPU-refittable slot.
    layout: Vec<(u64, bool)>,
    nodes: Index,
    faces: Buffer,
}
/// Stackless preorder nodes. A leaf stores its start and size in a single
/// word. Skip pointers and triangle offsets address the entire packed pool.
fn pack(nodes: &[Node], out: &mut Vec<Word>, base: usize) {
    let offset = out.len() / 2;
    for (i, node) in nodes.iter().enumerate() {
        let meta = if node.skip == i + 1 {
            ((base + node.first) << 3) | (node.end - node.first)
        } else {
            0
        };
        let skip = offset + node.skip;
        out.push(node.bounds.0.extend(f32::from_bits(skip as u32)).to_array());
        out.push(node.bounds.1.extend(f32::from_bits(meta as u32)).to_array());
    }
}
fn persistent(
    ctx: &NativeContext,
    batch: &mut NativeShaderBatch,
    data: &[Word],
) -> Result<(Buffer, NativeShaderResource), NativeError> {
    let bytes = bytemuck::cast_slice(data);
    if bytes.len() > ctx.adapter.limits().storage_buffer_bytes as usize {
        return Err(invalid("ray pool exceeds device storage limit"));
    }
    let buffer = Buffer::new(&ctx.adapter, bytes.len()).map_err(NativeError::Recording)?;
    let id = batch
        .batch
        .import_buffer(&buffer, &[(0, bytes)])
        .map_err(NativeError::Recording)?;
    Ok((buffer, NativeShaderResource(id)))
}
impl Geometry {
    fn upload(
        ctx: &NativeContext,
        batch: &mut NativeShaderBatch,
        meshes: &[&Mesh],
        scene: &Scene<'_>,
        hardware: bool,
        previous: Option<&Self>,
    ) -> Result<(Self, [NativeShaderResource; 2]), NativeError> {
        let mut poses = vec![None; meshes.len()];
        for inst in &scene.0.items {
            if let Some(p) = inst.pose {
                if !p.vertices.adapter.same_device(&ctx.adapter) {
                    return Err(invalid("foreign ray pose"));
                }
                let slot = meshes
                    .binary_search_by_key(&inst.mesh.1, |m| m.1)
                    .map_err(|_| invalid("missing ray pose"))?;
                poses[slot] = Some(p);
            }
        }
        let layout = meshes
            .iter()
            .zip(&poses)
            .map(|(m, p)| {
                if p.is_some() {
                    (m.3, true)
                } else {
                    (m.1, false)
                }
            })
            .collect::<Vec<_>>();
        let ids = meshes.iter().map(|m| m.1).collect();
        // Reuse only submitted matching topology. Pending batches may never
        // execute, and a second viewport can still hold the prior native AS.
        if poses.iter().any(Option::is_some)
            && let Some(old) =
                previous.filter(|g| g.layout == layout && g.faces.state.initialized.get())
        {
            let nodes = match &old.nodes {
                Index::Native(map) if hardware && map.built.get() => Some(Index::Native(
                    acceleration::build_with(ctx, meshes, scene, Some(map.clone()), &poses)?,
                )),
                Index::Compute(n) if !hardware => Some(Index::Compute(n.clone())),
                _ => None,
            };
            if let Some(nodes) = nodes {
                let pool = Self {
                    layout,
                    ids,
                    nodes,
                    starts: old.starts.clone(),
                    faces: old.faces.clone(),
                };
                let handles = pool.bind(batch)?;
                pool.patch(batch, &poses, meshes, handles)?;
                return Ok((pool, handles));
            }
        }
        let mut nodes = Vec::new();
        let mut faces = Vec::new();
        let mut starts = Vec::new();
        let mut attribute_base = 0u32;
        for mesh in meshes {
            if hardware {
                starts.push((faces.len() / 3) as u32);
            } else {
                starts.push((nodes.len() / 2) as u32);
                pack(&mesh.0.nodes, &mut nodes, faces.len() / 3);
            }
            if let Some(surface) = &mesh.2 {
                let base = attribute_base;
                attribute_base = u32::try_from(surface.words.len())
                    .ok()
                    .and_then(|n| base.checked_add(n))
                    .ok_or_else(|| invalid("attribute buffer too large"))?;
                for t in &mesh.0.items {
                    let indices = surface.corners[t.face as usize];
                    for (v, i) in [t.p, t.u, t.v].into_iter().zip(indices) {
                        faces.push(
                            v.extend(f32::from_bits(base + i * surface.stride))
                                .to_array(),
                        );
                    }
                }
            } else {
                for t in &mesh.0.items {
                    faces.extend([t.p, t.u, t.v].map(|v| v.extend(0.).to_array()));
                }
            }
        }
        if faces.is_empty() {
            nodes.push([0.; 4]);
            faces.push([0.; 4]);
        }
        let (nodes, n) = if hardware {
            let map = acceleration::build_with(ctx, meshes, scene, None, &poses)?;
            let id = NativeShaderResource(batch.batch.acceleration(&map));
            (Index::Native(map), id)
        } else {
            let (pool, id) = persistent(ctx, batch, &nodes)?;
            (Index::Compute(pool), id)
        };
        let (faces, f) = persistent(ctx, batch, &faces)?;
        let pool = Self {
            ids,
            starts,
            layout,
            nodes,
            faces,
        };
        pool.patch(batch, &poses, meshes, [n, f])?;
        Ok((pool, [n, f]))
    }
    fn patch(
        &self,
        batch: &mut NativeShaderBatch,
        poses: &[Option<&GpuPose>],
        meshes: &[&Mesh],
        [n, f]: [NativeShaderResource; 2],
    ) -> Result<(), NativeError> {
        let mut first = 0;
        for ((p, m), &start) in poses.iter().zip(meshes).zip(&self.starts) {
            if let Some(pose) = p {
                pose.patch(
                    batch,
                    first,
                    start,
                    f,
                    matches!(self.nodes, Index::Compute(_)).then_some(n),
                )?;
            }
            first += m.0.items.len() as u32;
        }
        Ok(())
    }
    fn bind(
        &self,
        batch: &mut NativeShaderBatch,
    ) -> Result<[NativeShaderResource; 2], NativeError> {
        let bind = |batch: &mut NativeShaderBatch, b: &Buffer| {
            batch
                .batch
                .import_buffer(b, &[])
                .map(NativeShaderResource)
                .map_err(NativeError::Recording)
        };
        let index = match &self.nodes {
            Index::Native(map) => NativeShaderResource(batch.batch.acceleration(map)),
            Index::Compute(b) => bind(batch, b)?,
        };
        Ok([index, bind(batch, &self.faces)?])
    }
    fn descriptors(
        &self,
        scene: &Scene<'_>,
        lights: &[Light],
        transport: Transport<'_>,
    ) -> Result<Vec<Word>, NativeError> {
        let tree = &scene.0;
        let mut data = Vec::new();
        pack(&tree.nodes, &mut data, 0);
        for inst in &tree.items {
            let mesh = self
                .ids
                .binary_search(&inst.mesh.1)
                .map_err(|_| invalid("missing ray geometry"))?;
            let m = inst.material;
            let color = Vec3::from_slice(&m.color);
            let (diffuse, emission) = if m.workflow == Workflow::Unlit {
                (Vec3::ZERO, color)
            } else {
                (
                    color * (1. - m.metallic),
                    Vec3::from(m.emissive) * m.emissive_strength,
                )
            };
            data.extend((0..3).map(|i| inst.inverse.row(i).to_array()));
            data.push(diffuse.extend(f32::from_bits(self.starts[mesh])).to_array());
            data.push(emission.extend(0.).to_array());
            if let Transport::Optical(atlas) = transport {
                let extended = inst.mesh.2.as_ref().is_some_and(|s| s.stride > 2);
                path::append_material(&mut data, m, atlas, extended)?;
            }
        }
        for light in lights {
            data.extend(light.encode()?);
        }
        if data.is_empty() {
            data.push([0.; 4]);
        }
        Ok(data)
    }
}
