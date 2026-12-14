//! GPU ray queries and diffuse probe integration. The host uploads one
//! immutable triangle hierarchy, then only descriptors for rigid placements,
//! light and material changes. No resolved probe ever returns to the CPU.
use super::*;
use crate::native::runtime::buffer::Buffer;
use crate::{
    NativeContext, NativeShaderBatch, NativeShaderResource, NativeSubmission, NativeTexture,
    ShaderPipeline, ShaderTextureFormat as F,
};
mod acceleration;
pub(super) mod path;
use acceleration::Index;
pub use acceleration::Traversal;
pub(in crate::native::scene3d) mod hybrid;
mod pipeline;
type Word = [f32; 4];
#[derive(Clone, Copy)]
enum Transport<'a> {
    Diffuse,
    Optical(Option<&'a crate::scene3d::pbr::Atlas>),
}
const LIVE_SIDE: u32 = 3;
struct Geometry {
    ids: Vec<u64>,
    starts: Vec<u32>,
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
        hardware: Option<&Scene<'_>>,
    ) -> Result<(Self, [NativeShaderResource; 2]), NativeError> {
        let mut nodes = Vec::new();
        let mut faces = Vec::new();
        let mut starts = Vec::new();
        let mut attribute_base = 0u32;
        for mesh in meshes {
            if hardware.is_some() {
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
        let (nodes, n) = if let Some(scene) = hardware {
            let map = acceleration::build(ctx, meshes, scene)?;
            let id = NativeShaderResource(batch.batch.acceleration(&map));
            (Index::Native(map), id)
        } else {
            let (pool, id) = persistent(ctx, batch, &nodes)?;
            (Index::Compute(pool), id)
        };
        let (faces, f) = persistent(ctx, batch, &faces)?;
        Ok((
            Self {
                ids: meshes.iter().map(|m| m.1).collect(),
                starts,
                nodes,
                faces,
            },
            [n, f],
        ))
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
/// One independently converging 3³ probe field. Each sweep shades 10,368
/// rays. A static field stops scheduling work after three diffuse bounces.
pub struct GpuVolume {
    side: u32,
    bounces: u32,
    geometry: Option<Geometry>,
    field: [NativeTexture; 2],
    rays: NativeTexture,
    kernel: ShaderPipeline,
    version: usize,
    sweeps: u32,
    bounds: [Vec3; 2],
    last: Vec<Word>,
    #[cfg(test)]
    uploads: u32,
}
impl GpuVolume {
    pub(in crate::native::scene3d) const SURFACE_BYTES: u64 =
        (2 * 400 + 384) * LIVE_SIDE.pow(3) as u64 * 16;
    /// # Errors
    /// Returns allocation and kernel construction errors.
    pub fn new(ctx: &NativeContext) -> Result<Self, NativeError> {
        Self::allocate(ctx, LIVE_SIDE, 3)
    }
    fn allocate(ctx: &NativeContext, side: u32, bounces: u32) -> Result<Self, NativeError> {
        if !(2..=8).contains(&side) || !(1..=16).contains(&bounces) {
            return Err(invalid("invalid GPU probe count or bounce count"));
        }
        let count = side.pow(3);
        let image = |size| ctx.create_texture_format(size, 1, false, F::Rgba32Float);
        Ok(Self {
            side,
            bounces,
            geometry: None,
            field: [image([100, count * 4])?, image([100, count * 4])?],
            rays: image([384, count])?,
            kernel: pipeline::build(count).map_err(|e| invalid(&e.to_string()))?,
            version: 0,
            sweeps: 0,
            bounds: [Vec3::ZERO; 2],
            last: vec![],
            #[cfg(test)]
            uploads: 0,
        })
    }
    #[cfg(test)]
    pub(super) const fn geometry_uploads(&self) -> u32 {
        self.uploads
    }
    pub(in crate::native::scene3d) const fn image(&self) -> &NativeTexture {
        &self.field[self.version]
    }
    /// Update in queue order. Existing radiance is reused across changes to
    /// light and object transforms while the same grid remains in place.
    /// # Errors
    /// Rejects invalid bounds, light parameters or device capacity overflow.
    pub fn update(
        &mut self,
        ctx: &NativeContext,
        scene: &Scene<'_>,
        lights: &[Light],
        lo: Vec3,
        hi: Vec3,
    ) -> Result<Option<NativeSubmission>, NativeError> {
        if !lo.cmplt(hi).all()
            || !(hi - lo).length().is_finite()
            || lights.len() > 17
            || !ctx.shares_device(&self.image().context)
        {
            return Err(invalid("invalid dynamic probe scene or device"));
        }
        let start = std::time::Instant::now();
        let mut meshes: Vec<_> = scene.0.items.iter().map(|s| s.mesh).collect();
        meshes.sort_unstable_by_key(|m| m.1);
        meshes.dedup_by_key(|m| m.1);
        let mut batch = NativeShaderBatch::new(ctx);
        let old = self
            .geometry
            .as_ref()
            .filter(|g| g.ids.iter().copied().eq(meshes.iter().map(|m| m.1)));
        let next = if old.is_none() {
            Some(Geometry::upload(ctx, &mut batch, &meshes, None)?)
        } else {
            None
        };
        let (pool, handles) = if let Some((g, h)) = &next {
            (g, *h)
        } else {
            let g = old.ok_or_else(|| invalid("missing probe pool"))?;
            (g, g.bind(&mut batch)?)
        };
        let data = pool.descriptors(scene, lights, Transport::Diffuse)?;
        let reset = next.is_some() || self.bounds != [lo, hi];
        let changed = reset
            || bytemuck::cast_slice::<_, u8>(&data) != bytemuck::cast_slice::<_, u8>(&self.last);
        if !changed && self.sweeps >= self.bounces {
            return Ok(None);
        }
        let tree = &scene.0;
        let control = [
            lo.extend((tree.nodes.len() * 2) as f32).to_array(),
            hi.extend((tree.nodes.len() * 2 + tree.items.len() * 5) as f32)
                .to_array(),
            [lights.len() as f32, f32::from(!reset), self.side as f32, 0.],
        ];
        // The first dispatch binds an initialized one-pixel texture as a
        // dummy history. No uninitialized float surface is sampled.
        let args = [
            batch.buffer(bytemuck::cast_slice(&control).to_vec())?,
            batch.buffer(bytemuck::cast_slice(&data).to_vec())?,
            handles[0],
            handles[1],
            if reset {
                NativeShaderResource(
                    batch
                        .batch
                        .float_table([1, 1], vec![0; 16])
                        .map_err(NativeError::Recording)?,
                )
            } else {
                batch.import_texture(self.image())?
            },
            batch.overwrite_texture(&self.rays)?,
            batch.overwrite_texture(&self.field[1 - self.version])?,
        ];
        batch.record(&self.kernel, &args)?;
        let receipt = batch.submit()?.measured("GPU irradiance probes", start, 0);
        if let Some((g, _)) = next {
            self.geometry = Some(g);
            #[cfg(test)]
            {
                self.uploads += 1;
            }
        }
        self.last = data;
        self.version = 1 - self.version;
        self.sweeps = if changed { 1 } else { self.sweeps + 1 };
        self.bounds = [lo, hi];
        Ok(Some(receipt))
    }
    pub(in crate::native::scene3d) fn binding(&self, gains: [f32; 2]) -> Option<Binding> {
        (self.sweeps > 0).then(|| Binding {
            bounds: self.bounds,
            image: self.image().clone(),
            gains,
            side: self.side,
        })
    }
}
pub(in crate::native::scene3d) struct Binding {
    pub(in crate::native::scene3d) side: u32,
    pub(in crate::native::scene3d) bounds: [Vec3; 2],
    pub(in crate::native::scene3d) image: NativeTexture,
    pub(in crate::native::scene3d) gains: [f32; 2],
}
impl crate::scene3d::Renderer3D {
    /// Use the newest completed or queued probe map instead of a static bake.
    /// Rebind after each sweep. Passing None restores the scene's baked grid.
    /// # Errors
    /// Rejects uninitialized or foreign probe maps and non-unit gains.
    pub fn set_dynamic_probes(
        &mut self,
        field: Option<&GpuVolume>,
        gains: [f32; 2],
    ) -> Result<(), NativeError> {
        self.irradiance = if let Some(grid) = field {
            if !self.context.shares_device(&grid.image().context)
                || gains.iter().any(|v| !(0. ..=1.).contains(v))
            {
                return Err(invalid("foreign probe map or invalid gain"));
            }
            Some(
                grid.binding(gains)
                    .ok_or_else(|| invalid("empty dynamic probe field"))?,
            )
        } else {
            None
        };
        Ok(())
    }
}
impl Scene<'_> {
    /// Render a probe atlas offline. All bounces execute in queue order.
    /// Only the finished map crosses back to the host for serialization.
    /// # Errors
    /// Requires 2–8 probes along each axis, 1–16 bounces and a compatible
    /// compute device. Reports recording, submission and readback errors.
    pub fn bake(
        &self,
        ctx: &NativeContext,
        lights: &[Light],
        lo: Vec3,
        hi: Vec3,
        side: u32,
        bounces: u32,
    ) -> Result<Vec<Word>, NativeError> {
        use crate::native::scene3d::{ComputeBatch, record_passes};
        let mut grid = GpuVolume::allocate(ctx, side, bounces)?;
        let submissions = record_passes(|work| {
            for _ in 0..bounces {
                if let Some(ticket) = grid.update(ctx, self, lights, lo, hi)? {
                    work.push(ticket);
                }
            }
            Ok(())
        })?;
        for ticket in submissions {
            ticket.wait()?;
        }
        let mut read = ComputeBatch::new();
        let image = read
            .import_texture(grid.image())
            .map_err(NativeError::Recording)?;
        read.readback(image).map_err(NativeError::Recording)?;
        let pixels = ctx.submit_compute(&read)?.readback()?;
        let stride = crate::scene3d::pbr::probes::DYNAMIC_TEXELS;
        let mut texels = Vec::with_capacity(side.pow(3) as usize * stride);
        for rows in pixels[0].as_chunks::<{ 400 * 16 }>().0 {
            texels.extend(
                rows[..stride * 16]
                    .as_chunks::<16>()
                    .0
                    .iter()
                    .map(|word| bytemuck::pod_read_unaligned::<Word>(word)),
            );
        }
        if !(ProbeGrid {
            min: lo,
            max: hi,
            side,
            texels: &texels,
            diffuse: 1.,
            reflections: 1.,
        })
        .valid()
        {
            return Err(invalid("invalid baked probe radiance"));
        }
        Ok(texels)
    }
}
