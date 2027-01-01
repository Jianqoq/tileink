//! Portable compute traversal. Object, index, material, UV and mask numbering
//! are shared with rasterization and device queries. BLASes are built once
//! per distinct geometry, never per placement or per camera.
use super::super::{
    EXACT, Layout, QueryFlags, TraceScene, cache::InstanceKey, opacity::Opacity, update,
};
use super::{
    Mat4, Result, invalid, pbr,
    tree::{self, Box3, Row},
};
use crate::native::runtime::{buffer::Buffer, ray::MeshInput};
use crate::scene3d::{Mesh, Vertex};
use crate::{NativeContext, NativeError, NativeShaderBatch, NativeShaderResource as Res};
use std::{
    cell::{OnceCell, RefCell},
    collections::{HashMap, HashSet},
    rc::{Rc, Weak},
};

pub(in crate::native::scene3d) struct Source {
    vertices: Rc<[u32]>,
    indices: Box<[u32]>,
    stride: usize,
    nodes: OnceCell<Vec<Row>>,
}
impl Source {
    pub(in crate::native::scene3d) fn new(
        vertices: &[Vertex],
        indices: &[u32],
        attrs: Option<&[pbr::Attributes]>,
    ) -> Result<Self> {
        let packed;
        let data = if let Some(a) = attrs {
            packed = pbr::pack_vertices(vertices, a)?;
            bytemuck::cast_slice::<_, u32>(&packed)
        } else {
            bytemuck::cast_slice::<_, u32>(vertices)
        };
        Ok(Self {
            vertices: Rc::from(data),
            indices: indices.into(),
            stride: data.len() / vertices.len(),
            nodes: OnceCell::new(),
        })
    }
    pub(in crate::native::scene3d) fn reindexed(&self, indices: &[u32]) -> Self {
        Self {
            vertices: Rc::clone(&self.vertices),
            indices: indices.into(),
            stride: self.stride,
            nodes: OnceCell::new(),
        }
    }
    fn blas(&self) -> Result<&[Row]> {
        if let Some(data) = self.nodes.get() {
            return Ok(data);
        }
        let position = |i: u32| {
            let base = i as usize * self.stride;
            glam::Vec3::new(
                f32::from_bits(self.vertices[base]),
                f32::from_bits(self.vertices[base + 1]),
                f32::from_bits(self.vertices[base + 2]),
            )
        };
        let tree = tree::build(self.indices.as_chunks::<3>().0.iter().map(|tri| {
            let [a, b, c] = tri.map(position);
            Box3 {
                low: a.min(b).min(c),
                high: a.max(b).max(c),
            }
        }))?;
        let _ = self.nodes.set(tree);
        self.nodes
            .get()
            .map(Vec::as_slice)
            .ok_or_else(|| invalid("software tree initialization failed"))
    }
}

impl Mesh {
    /// Retain immutable triangle data for explicit software queries, even on
    /// an RT device. On non-RT adapters regular `Mesh::new` and `with_attributes`
    /// already do this. No additional copy is made by the hardware default.
    /// # Errors
    /// Invalid geometry, attribute counts, or device allocation errors.
    pub fn with_software_queries(
        ctx: &NativeContext,
        v: &[Vertex],
        i: &[u32],
        attributes: Option<&[pbr::Attributes]>,
    ) -> Result<Self> {
        let mut mesh = if let Some(extra) = attributes {
            Self::with_attributes(ctx, v, i, extra)?
        } else {
            Self::new(ctx, v, i)?
        };
        if mesh.software.is_none() {
            mesh.software = Some(Rc::new(Source::new(v, i, attributes)?));
        }
        Ok(mesh)
    }
}

// A failed submission must not mark a stream initialized. The native batch
// owns this bit and handles the first upload as part of its queue submission.
struct Resident {
    device: Buffer,
    pending: RefCell<Vec<u32>>,
}
impl Resident {
    fn new(ctx: &NativeContext, data: Vec<u32>) -> Result<Self> {
        let bytes = data
            .len()
            .checked_mul(4)
            .ok_or_else(|| invalid("query buffer overflow"))?;
        Ok(Self {
            device: Buffer::new(&ctx.adapter, bytes).map_err(NativeError::Recording)?,
            pending: RefCell::new(data),
        })
    }
    fn bind(&self, b: &mut NativeShaderBatch) -> Result<Res> {
        let mut pending = self.pending.borrow_mut();
        if self.device.state.initialized.get() && !pending.is_empty() {
            *pending = vec![];
        }
        let row = [(0, bytemuck::cast_slice::<_, u8>(&pending))];
        let upload = if pending.is_empty() {
            &[][..]
        } else {
            &row[..]
        };
        b.batch
            .import_buffer(&self.device, upload)
            .map(Res)
            .map_err(NativeError::Recording)
    }
    fn bytes(&self) -> u64 {
        u64::from(self.device.state.size)
    }
}
fn append(data: &mut Vec<u32>, words: &[u32]) -> Result<u32> {
    if words.len() > (u32::MAX as usize / 4).saturating_sub(data.len()) {
        return Err(invalid("software acceleration address space exceeded"));
    }
    let offset = (data.len() * 4) as u32;
    data.extend_from_slice(words);
    Ok(offset)
}
fn assemble(sources: &[Rc<Source>]) -> Result<Vec<u32>> {
    let mut data = vec![0u32; 4 * sources.len().max(1)];
    for (i, source) in sources.iter().enumerate() {
        let v = append(&mut data, &source.vertices)?;
        let f = append(&mut data, &source.indices)?;
        let b = append(&mut data, bytemuck::cast_slice(source.blas()?))?;
        data[4 * i..4 * i + 4].copy_from_slice(&[v, f, v, b]);
    }
    Ok(data)
}

pub(in crate::native::scene3d::sampling::scene) struct Scene {
    data: Rc<Resident>,
    top: Resident,
    objects: Resident,
    pub identity: Rc<()>,
    pub parent: Option<Weak<()>>,
    inputs: Vec<MeshInput>,
    sources: Vec<Rc<Source>>,
    keys: Vec<InstanceKey>,
    opacity: Opacity,
    /// The first unchanged frame after movement flushes old transforms.
    stale_motion: bool,
    pub triangles: u64,
}

impl TraceScene for Scene {
    fn identity(&self) -> &Rc<()> {
        &self.identity
    }
    fn instances(&self) -> &[InstanceKey] {
        &self.keys
    }
    fn meshes(&self) -> &[MeshInput] {
        &self.inputs
    }
    fn opacity(&self) -> &Opacity {
        &self.opacity
    }
    fn has_gpu_transforms(&self) -> bool {
        false
    }
    fn descriptors(&self) -> Layout {
        Layout {
            meshes: 1,
            software: true,
            masks: self.opacity.images.len() as u32,
            opacity: !self.opacity.rows.is_empty(),
            transport_masks: !self.opacity.transport_masks.is_empty(),
            ..Layout::default()
        }
    }
    fn bind(&self, b: &mut NativeShaderBatch) -> Result<Vec<Res>> {
        let mut inputs = vec![self.data.bind(b)?, self.top.bind(b)?, self.objects.bind(b)?];
        if !self.opacity.images.is_empty() {
            let imported = self
                .opacity
                .images
                .iter()
                .map(|t| b.import_texture(t))
                .collect::<Result<Vec<_>>>()?;
            inputs.push(b.texture_table(&imported)?);
        }
        Ok(inputs)
    }
}

fn input(mesh: &Mesh, source: &Source) -> Result<MeshInput> {
    Ok(MeshInput {
        local_bounds: mesh.bounds.extents().map(glam::Vec3::from),
        emitter_bounds: mesh.emitter_bounds.clone(),
        #[cfg(feature = "dx12")]
        closed_box_faces: None,
        geometry: mesh.exact()?,
        vertices: mesh.vertices as u32,
        indices: mesh.count,
        stride: (source.stride * 4) as u32,
        primitive_id: mesh.primitive_id,
        cutout: None,
        cluster_width: mesh.cluster_width,
        clas_pool: Rc::clone(&mesh.context.mega_geometry.clas),
        ray_partition: None,
        lod: None,
        clustered: false,
        previous: None,
        cached: None,
        pose: None,
        refresh: false,
        compact: None,
    })
}
fn write_transform(out: &mut Vec<u32>, m: Mat4) -> Result<()> {
    if !m.is_finite() {
        return Err(invalid("singular software transform"));
    }
    for row in &m.transpose().to_cols_array_2d()[..3] {
        out.extend(row.map(f32::to_bits));
    }
    Ok(())
}

impl Scene {
    pub fn bytes(&self) -> u64 {
        self.top.bytes() + self.data.bytes() + self.objects.bytes()
    }
    pub fn prepare<'a>(
        slot: &'a mut Option<Self>,
        ctx: &NativeContext,
        scene: &pbr::Scene<'_>,
    ) -> Result<&'a Self> {
        if scene.instances.len() > EXACT {
            return Err(invalid("too many hybrid objects"));
        }
        let opacity = Opacity::new(scene, 0.5, true)?;
        let mut slots = HashMap::new();
        let mut unique = HashSet::new();
        let mut inputs = Vec::new();
        let mut sources = Vec::new();
        let mut keys = Vec::with_capacity(scene.instances.len());
        let mut triangles = 0;
        for inst in scene.instances {
            let mesh = inst.geometry.original;
            if !ctx.shares_device(&mesh.context)
                || inst.material >= scene.materials.len()
                || !unique.insert(inst.motion_id)
            {
                return Err(invalid(
                    "foreign mesh, invalid material or duplicate hybrid motion ID",
                ));
            }
            if inst.geometry.stream.is_some() {
                return Err(invalid(
                    "GPU pose stream has no CPU-evaluated software BVH. Supply the deformed triangle stream",
                ));
            }
            if mesh.count as usize / 3 > EXACT {
                return Err(invalid("too many primitives per software mesh"));
            }
            update::validate(inst.model)?;
            let source = mesh.software.as_ref().ok_or_else(|| {
                invalid("software queries on an RT adapter require Mesh::with_software_queries")
            })?;
            let i = match slots.entry(Rc::as_ptr(source)) {
                std::collections::hash_map::Entry::Occupied(v) => *v.get(),
                std::collections::hash_map::Entry::Vacant(v) => {
                    inputs.push(input(mesh, source)?);
                    sources.push(Rc::clone(source));
                    *v.insert(sources.len() - 1)
                }
            };
            let mask = opacity
                .transport_masks
                .get(inst.material)
                .copied()
                .unwrap_or(255);
            keys.push(InstanceKey {
                id: inst.motion_id,
                slot: i,
                model: inst.model,
                material: inst.material,
                policy: QueryFlags {
                    mask,
                    endpoints: false,
                },
                limit: 0,
                anchor: None,
                alpha: opacity.index(inst.material),
                uv_pattern: mesh.uv_pattern,
            });
            triangles += u64::from(mesh.count / 3);
        }
        let old = slot.as_ref();
        let reuse = old.filter(|s| {
            s.sources.len() == sources.len()
                && s.sources
                    .iter()
                    .zip(&sources)
                    .all(|(a, b)| Rc::ptr_eq(a, b))
        });
        let previous = reuse.filter(|s| {
            s.keys.len() == keys.len()
                && s.opacity == opacity
                && s.keys
                    .iter()
                    .zip(&keys)
                    .all(|(a, b)| a.id == b.id && a.slot == b.slot && a.material == b.material)
        });
        if !previous.is_some_and(|s| !s.stale_motion && s.keys == keys) {
            let data = if let Some(prev) = reuse {
                Rc::clone(&prev.data)
            } else {
                Rc::new(Resident::new(ctx, assemble(&sources)?)?)
            };
            let mut objects = vec![opacity.object_header(keys.len(), 0, keys.len())];
            let mut bounds = Vec::with_capacity(keys.len());
            let mut top = vec![0; 4];
            let mut moved = false;
            for (i, k) in keys.iter().enumerate() {
                let stream = &inputs[k.slot];
                let [low, high] = stream.local_bounds;
                bounds.push(Box3 { low, high }.world(k.model)?);
                objects.extend(k.object_rows(stream, None, i, 0, &opacity));
                let before = previous.map_or(k.model, |s| s.keys[i].model);
                moved |= before != k.model;
                write_transform(&mut top, k.model.inverse())?;
                write_transform(&mut top, before)?;
                top.extend([u32::from(k.policy.mask), 1, 0, 0]);
            }
            top[0] = append(&mut top, bytemuck::cast_slice(&tree::build(bounds)?))?;
            opacity.append(&mut objects);
            let next = Self {
                data,
                top: Resident::new(ctx, top)?,
                objects: Resident::new(ctx, bytemuck::cast_slice(&objects).to_vec())?,
                identity: Rc::new(()),
                parent: previous.map(|s| Rc::downgrade(&s.identity)),
                stale_motion: moved,
                keys,
                inputs,
                opacity,
                triangles,
                sources,
            };
            *slot = Some(next);
        }
        slot.as_ref()
            .ok_or_else(|| invalid("missing software scene"))
    }
}
