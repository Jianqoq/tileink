//! Each capture publishes a new packed vertex allocation. DXR and Vulkan
//! consume it on the same queue. No deformed positions cross the host.
//! Compute traversal uses the same vertex order and refits the stackless BVH.
use super::*;
use crate::native::runtime::buffer::Buffer;
use crate::scene3d::deform::Stream;
use crate::{
    NativeShaderBatch, NativeShaderResource, NativeSubmission, ShaderBinding,
    ShaderBindingKind as B, ShaderDispatch, ShaderKernel, ShaderPass, ShaderPipeline,
    ShaderResource, ShaderResourceKind as R, ShaderSources, ShaderTextureFormat,
};
pub struct PoseSource {
    mesh: Mesh,
    count: usize,
    table: Vec<u32>,
    indices: std::cell::OnceCell<Buffer>,
}
pub struct GpuPose {
    mesh: Mesh,
    bounds: Bounds,
    pub(super) vertices: Buffer,
}
fn kernel(name: &str, count: u32, inputs: &[(&str, B)]) -> Result<ShaderPipeline, NativeError> {
    let layout = inputs
        .iter()
        .enumerate()
        .map(|(i, (label, kind))| ShaderBinding {
            slot: i as u32,
            name: (*label).into(),
            kind: *kind,
        })
        .collect();
    let k = ShaderKernel::new(
        ShaderSources {
            hlsl: Some(format!(
                "#define {name}_PASS 1\n{}",
                include_str!("../../../../shaders/pose_rays.hlsl")
            )),
            metal: Some(format!(
                "#define {name}_PASS 1\n{}",
                include_str!("../../../../shaders/pose_rays.metal")
            )),
        },
        name,
        [64, 1, 1],
        layout,
    )
    .map_err(|e| invalid(&e.to_string()))?;
    let resources = inputs
        .iter()
        .enumerate()
        .map(|(index, (_, b))| ShaderResource::External {
            index,
            kind: match b {
                B::Texture => R::Texture(ShaderTextureFormat::Rgba32Float),
                _ => R::Buffer,
            },
        })
        .collect();
    ShaderPipeline::new(
        resources,
        vec![ShaderPass {
            kernel: k,
            bindings: (0..inputs.len()).map(|i| (i as u32, i)).collect(),
            dispatch: ShaderDispatch::Groups([
                count.div_ceil(64).min(32768),
                count.div_ceil(64 * 32768),
                1,
            ]),
        }],
    )
    .map_err(|e| invalid(&e.to_string()))
}
impl PoseSource {
    /// Retain even bind-pose degenerates. Morph targets can open them.
    /// # Errors
    /// Rejects empty, invalid or oversized geometry.
    pub fn new(vertices: &[Vertex], indices: &[u32]) -> Result<Self, NativeError> {
        if indices.is_empty() || indices.len() > u32::MAX as usize / 16 {
            return Err(invalid("invalid animated ray mesh size"));
        }
        let mesh = Mesh::build_inner(vertices, indices, None, true)?;
        let mut table = vec![indices.len() as u32, mesh.0.nodes.len() as u32];
        for t in &mesh.0.items {
            table.extend(indices.as_chunks::<3>().0[t.face as usize]);
        }
        for n in &mesh.0.nodes {
            table.extend([n.first as u32, n.end as u32]);
        }
        Ok(Self {
            mesh,
            table,
            count: vertices.len(),
            indices: std::cell::OnceCell::default(),
        })
    }
    /// Schedule after deformation. The caller retains the receipt for profiling.
    /// # Errors
    /// Rejects unevaluated, incompatible or cross-device streams.
    pub fn capture(&self, stream: &Stream) -> Result<(GpuPose, NativeSubmission), NativeError> {
        let start = std::time::Instant::now();
        let ctx = &stream.image.context;
        let [lo, hi] = stream
            .bounds
            .get()
            .ok_or_else(|| invalid("unevaluated ray stream"))?;
        let size = self.mesh.0.items.len() * 36 + self.mesh.0.nodes.len() * 8;
        if stream.count != self.count
            || !lo.is_finite()
            || !hi.is_finite()
            || size > ctx.adapter.limits().storage_buffer_bytes as usize
        {
            return Err(invalid("incompatible posed geometry"));
        }
        let mut batch = NativeShaderBatch::new(ctx);
        let input = batch.import_texture(&stream.image)?;
        let table = bytemuck::cast_slice(&self.table);
        let resident = if let Some(previous) = self.indices.get() {
            if !previous.adapter.same_device(&ctx.adapter) {
                return Err(invalid("foreign ray topology"));
            }
            previous.clone()
        } else {
            Buffer::new(&ctx.adapter, table.len()).map_err(NativeError::Recording)?
        };
        let initial = [(0, table)];
        let topology = NativeShaderResource(
            batch
                .batch
                .import_buffer(
                    &resident,
                    if self.indices.get().is_some() {
                        &[]
                    } else {
                        &initial
                    },
                )
                .map_err(NativeError::Recording)?,
        );
        let vertices = Buffer::new(&ctx.adapter, size).map_err(NativeError::Recording)?;
        let output = NativeShaderResource(
            batch
                .batch
                .overwrite_buffer(&vertices)
                .map_err(NativeError::Recording)?,
        );
        batch.record(
            &kernel(
                "gather_pose",
                self.table[0],
                &[
                    ("positions", B::Texture),
                    ("topology", B::ReadBuffer),
                    ("packed_pose", B::ReadWriteBuffer),
                ],
            )?,
            &[input, topology, output],
        )?;
        let work = batch.submit()?.measured("Ray vertices", start, 0);
        let _ = self.indices.set(resident);
        let mesh = Mesh(
            std::sync::Arc::clone(&self.mesh.0),
            next_mesh_id(),
            None,
            self.mesh.3,
        );
        Ok((
            GpuPose {
                mesh,
                bounds: Bounds(lo, hi),
                vertices,
            },
            work,
        ))
    }
}
impl GpuPose {
    #[must_use]
    pub fn instance<'a>(&'a self, world: Mat4, material: &'a Material) -> Option<Instance<'a>> {
        let mut inst = Instance::new(&self.mesh, world, material)?;
        inst.pose = Some(self);
        inst.bounds = self.bounds.transform(world);
        (inst.bounds.0.is_finite() && inst.bounds.1.is_finite()).then_some(inst)
    }
    pub(super) fn patch(
        &self,
        batch: &mut NativeShaderBatch,
        first: u32,
        node: u32,
        faces: NativeShaderResource,
        nodes: Option<NativeShaderResource>,
    ) -> Result<(), NativeError> {
        let input = NativeShaderResource(
            batch
                .batch
                .import_buffer(&self.vertices, &[])
                .map_err(NativeError::Recording)?,
        );
        let config = [
            self.mesh.0.items.len() as u32,
            first,
            self.mesh.0.nodes.len() as u32,
            node,
        ];
        let args = batch.buffer(bytemuck::bytes_of(&config).to_vec())?;
        let mut layout = vec![
            ("packed_pose", B::ReadBuffer),
            ("parameters", B::ReadBuffer),
            ("faces", B::ReadWriteBuffer),
        ];
        let mut resources = vec![input, args, faces];
        if let Some(n) = nodes {
            layout.push(("nodes", B::ReadWriteBuffer));
            resources.push(n);
        }
        batch.record(
            &kernel(
                if nodes.is_some() {
                    "refit_pose"
                } else {
                    "write_pose"
                },
                config[0],
                &layout,
            )?,
            &resources,
        )
    }
}
