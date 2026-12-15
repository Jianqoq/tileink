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
mod energy;
pub(in crate::native::scene3d) mod hybrid;
mod pipeline;
pub(super) use energy::SourceEnergy;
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
/// A cached probe field. Defaults to 3³ probes, one 10,368-ray sweep per
/// update, stopping after three diffuse bounces in static scenes.
pub struct GpuVolume {
    side: u32,
    bounces: u32,
    per_frame: u32,
    geometry: Option<Geometry>,
    sources: Vec<u64>,
    field: [NativeTexture; 2],
    rays: NativeTexture,
    // Two float4s per incident ray, refreshed on geometry, light, material
    // or lattice changes. No allocation for one-bounce volumes.
    direct: Option<Buffer>,
    kernel: ShaderPipeline,
    version: usize,
    sweeps: u32,
    bounds: [Vec3; 2],
    last: Vec<Word>,
    energy: SourceEnergy,
    #[cfg(test)]
    uploads: u32,
}
impl GpuVolume {
    /// Choose cubic resolution, convergence limit and work per moving frame.
    /// Each iteration reads the last complete grid, never its own writes.
    /// # Errors
    /// Requires 2 to 8 probes per axis and 1 to 16 bounces, with no more
    /// work per frame than the convergence limit.
    pub fn with_quality(
        ctx: &NativeContext,
        side: u32,
        bounces: u32,
        per_frame: u32,
    ) -> Result<Self, NativeError> {
        if per_frame == 0 || per_frame > bounces {
            return Err(invalid("invalid probe work budget"));
        }
        let mut volume = Self::allocate(ctx, side, bounces)?;
        volume.per_frame = per_frame;
        Ok(volume)
    }

    #[must_use]
    pub const fn quality(&self) -> [u32; 3] {
        [self.side, self.bounces, self.per_frame]
    }

    /// Retain the exact lattice during small rigid movements. An expanding
    /// scene that crosses the padded guard band starts a fresh capture.
    #[must_use]
    pub fn fit(&self, lo: Vec3, hi: Vec3) -> [Vec3; 2] {
        let span = (hi - lo).max_element().max(0.001);
        let guard = Vec3::splat(span * 0.02);
        if self.sweeps > 0
            && self.bounds[0].cmple(lo - guard).all()
            && self.bounds[1].cmpge(hi + guard).all()
            && (self.bounds[1] - self.bounds[0]).max_element() <= span * 2.
        {
            return self.bounds;
        }
        let pad = Vec3::splat(span * 0.1);
        [lo - pad, hi + pad]
    }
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
            per_frame: 1,
            geometry: None,
            sources: Vec::new(),
            field: [image([100, count * 4])?, image([100, count * 4])?],
            rays: image([384, count])?,
            direct: if bounces > 1 {
                Some(
                    Buffer::new(&ctx.adapter, count as usize * 384 * 32)
                        .map_err(NativeError::Recording)?,
                )
            } else {
                None
            },
            kernel: pipeline::build(count).map_err(|e| invalid(&e.to_string()))?,
            version: 0,
            sweeps: 0,
            bounds: [Vec3::ZERO; 2],
            last: vec![],
            energy: SourceEnergy::default(),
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
            Some(Geometry::upload(
                ctx,
                &mut batch,
                &meshes,
                scene,
                false,
                self.geometry.as_ref(),
            )?)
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
        // A new pose replaces the uploaded BVH, not the probe lattice.
        // Identity must ignore volatile upload IDs and BVH leaf order.
        let sources = next.as_ref().map(|_| {
            let mut keys: Vec<_> = meshes.iter().map(|s| s.3).collect();
            keys.sort_unstable();
            keys.dedup();
            keys
        });
        let reset =
            self.bounds != [lo, hi] || sources.as_ref().is_some_and(|ids| *ids != self.sources);
        let changed = next.is_some()
            || reset
            || bytemuck::cast_slice::<_, u8>(&data) != bytemuck::cast_slice::<_, u8>(&self.last);
        if !changed && self.sweeps >= self.bounces {
            return Ok(None);
        }
        let tree = &scene.0;
        let energy = SourceEnergy::measure(scene, lights);
        let gain = energy.history_gain(self.energy);
        let control = [
            lo.extend((tree.nodes.len() * 2) as f32).to_array(),
            hi.extend((tree.nodes.len() * 2 + tree.items.len() * 5) as f32)
                .to_array(),
            [
                lights.len() as f32,
                f32::from(!reset),
                self.side as f32,
                f32::from(changed && !reset),
            ],
            gain.extend(if self.direct.is_none() {
                -1.
            } else {
                f32::from(!changed)
            })
            .to_array(),
        ];
        // The first dispatch binds an initialized one-pixel texture as a
        // dummy history. No uninitialized float surface is sampled.
        let mut args = [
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
            if let Some(cache) = &self.direct {
                let id = if changed {
                    batch.batch.overwrite_buffer(cache)
                } else {
                    batch.batch.import_buffer(cache, &[])
                };
                NativeShaderResource(id.map_err(NativeError::Recording)?)
            } else {
                batch.buffer(vec![0; 16])?
            },
        ];
        let done = if changed { 0 } else { self.sweeps };
        let count = self.per_frame.min(self.bounces - done);
        let mut version = self.version;
        for i in 0..count {
            if i > 0 {
                if changed && i == 1 {
                    let mut reuse = control;
                    reuse[2][1] = 1.;
                    reuse[2][3] = 0.;
                    reuse[3] = [1.; 4];
                    args[0] = batch.buffer(bytemuck::cast_slice(&reuse).to_vec())?;
                }
                args[4] = args[6];
                args[6] = batch.overwrite_texture(&self.field[1 - version])?;
            }
            batch.record(&self.kernel, &args)?;
            version = 1 - version;
        }
        let receipt = batch.submit()?.measured("GPU irradiance probes", start, 0);
        if let Some((g, _)) = next {
            self.geometry = Some(g);
            #[cfg(test)]
            {
                self.uploads += 1;
            }
        }
        if let Some(keys) = sources {
            self.sources = keys;
        }
        self.energy = energy;
        self.last = data;
        self.version = version;
        self.sweeps = done + count;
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
