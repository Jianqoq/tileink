//! Produce native build inputs from the resident object table. Only the small
//! address/flags stream crosses the bus, never a second array of transforms.
use super::super::gpu::program;
use super::{
    NativeError, NativeShaderBatch, NativeShaderResource as Res, QueryView, Result, invalid,
};
use crate::native::runtime::buffer::{Buffer, State};
use crate::{ShaderBindingKind as B, ShaderResourceKind as R, ShaderSources};
use std::{cell::Cell, rc::Rc};
impl QueryView {
    // Vulkan can populate the BLAS input in-place without a pair of
    // image transitions per mesh. The build's existing memory barrier
    // publishes these writes to both the builder and hit reconstruction.
    #[cfg(feature = "vulkan")]
    fn prepare_poses(&self, b: &mut NativeShaderBatch) -> Result<()> {
        use crate::ShaderTextureFormat as F;
        for (slot, allocation) in self.map.native.pose_updates() {
            let pose = self.inputs[slot]
                .pose
                .as_ref()
                .ok_or_else(|| invalid("missing BLAS pose"))?;
            let [width, height] = pose.size;
            let image = b.import_texture(&pose.texture(&b.context))?;
            let vertices = Buffer {
                adapter: self.map.adapter.clone(),
                state: Rc::new(State {
                    allocation,
                    size: width * height * 16,
                    initialized: Cell::new(false),
                }),
            };
            let dst = Res(b
                .batch
                .overwrite_buffer(&vertices)
                .map_err(NativeError::Recording)?);
            let pipeline = program(
                ShaderSources {
                    hlsl: Some(include_str!("../../../../shaders/sampling/scene/pose.hlsl").into()),
                    metal: None,
                },
                "scene_pose",
                [width / 8, height * 8],
                &[R::Texture(F::Rgba32Float), R::Buffer],
                vec![
                    (0, "pose_atlas", B::Texture),
                    (1, "vertices", B::ReadWriteBuffer),
                ],
            )
            .map_err(|e| invalid(&e.to_string()))?;
            b.record(&pipeline, &[image, dst])?;
        }
        Ok(())
    }
    pub(super) fn prepare_cluster_vertices(
        &self,
        b: &mut NativeShaderBatch,
        map: Res,
    ) -> Result<Option<Res>> {
        let Some((plan, allocation)) = self.map.native.cluster_positions() else {
            return Ok(None);
        };
        let positions = Buffer {
            adapter: self.map.adapter.clone(),
            state: Rc::new(State {
                allocation,
                size: plan.vertex_bytes,
                initialized: Cell::new(false),
            }),
        };
        let dst = Res(b
            .batch
            .overwrite_buffer(&positions)
            .map_err(NativeError::Recording)?);
        let meshes = self.descriptors().meshes;
        for job in &plan.slots {
            let Some(offset) = job.position_offset else {
                continue;
            };
            let input = &self.inputs[job.index];
            let count = job.clas.data[6];
            let info = [
                job.index as u32 * 3,
                count,
                input.vertex_stride(),
                offset,
                if input.ray_partition.is_some() {
                    input.indices
                } else {
                    0
                },
            ];
            let groups = count.div_ceil(64);
            let mut kinds = vec![R::Acceleration, R::Buffer, R::Buffer];
            let mut slots = vec![
                (30, "mesh_buffers", B::GeometryTable(meshes)),
                (0, "info", B::ReadBuffer),
                (1, "positions", B::ReadWriteBuffer),
            ];
            let mut args = vec![map, b.buffer(bytemuck::bytes_of(&info).to_vec())?, dst];
            let mut source = format!("#define TI_MESH_SLOTS {meshes}\n");
            if let Some(pose) = &input.pose {
                if cfg!(feature = "vulkan") {
                    source.push_str("#define TI_POSE_TEXTURE 1\n");
                    kinds.push(R::Texture(crate::ShaderTextureFormat::Rgba32Float));
                    slots.push((2, "pose_atlas", B::Texture));
                    args.push(b.import_texture(&pose.texture(&b.context))?);
                } else {
                    source.push_str("#define TI_POSE_BUFFER 1\n");
                }
            }
            source.push_str(include_str!(
                "../../../../shaders/sampling/scene/cluster_vertices.hlsl"
            ));
            let pipeline = program(
                ShaderSources {
                    hlsl: Some(source),
                    metal: None,
                },
                "cluster_vertices",
                [groups.min(65535) * 8, groups.div_ceil(65535) * 8],
                &kinds,
                slots,
            )
            .map_err(|e| invalid(&e.to_string()))?;
            b.record(&pipeline, &args)?;
        }
        Ok(Some(dst))
    }
    pub(super) fn prepare(&self, b: &mut NativeShaderBatch, objects: Res) -> Result<Option<Res>> {
        #[cfg(feature = "vulkan")]
        self.prepare_poses(b)?;
        let records = &self.map.native.metadata;
        let stream = self.motion.as_ref();
        // An ordinary TLAS can consume the existing descriptors directly.
        // At revision wrap we must still clear per-instance dirty stamps.
        if (records.is_empty() && stream.is_none())
            || (self.placements_held()
                && stream.is_some_and(|s| s.layout.is_none())
                && self.revision != 0)
        {
            return Ok(None);
        }
        let partitioned = self.map.partition.is_some();
        let n = stream.map_or(records.len(), |_| self.capacity()) as u32;
        let bytes = if partitioned {
            32 + n as usize * 104
        } else {
            self.capacity() * 64
        };
        // Full builds write all slots including spare ones. Sparse updates only
        // target an initialized descriptor array belonging to the previous build.
        let dest = Buffer {
            adapter: self.map.adapter.clone(),
            state: Rc::new(State {
                allocation: self.map.native.descriptors(),
                size: u32::try_from(bytes).map_err(|_| invalid("scene build input too large"))?,
                initialized: Cell::new(true),
            }),
        };
        // Counter and WRITE_INSTANCE arguments share the native allocation.
        // Reset before dispatch. An unchanged frame leaves the op count at zero.
        let compact = partitioned && stream.is_some() && !self.map.regroup;
        // Dense refits retain the partition assignment and spare records.
        // The command count covers only the occupied prefix.
        let header = if self.dense_partition() {
            self.map.native.partition_header(self.keys.len(), false)
        } else {
            self.map.native.partition_header(n as usize, compact)
        };
        let init = header.as_ref().map(|v| (0, bytemuck::bytes_of(v)));
        let dst = Res(b
            .batch
            .import_buffer(&dest, init.as_slice())
            .map_err(NativeError::Recording)?);
        if stream.is_some_and(|s| s.reuse_dense) {
            return Ok(Some(dst));
        }
        let mut bytes = Vec::with_capacity(16 + 16 * records.len());
        bytes.extend_from_slice(bytemuck::bytes_of(&[n, u32::from(partitioned), 0, 0]));
        bytes.extend_from_slice(bytemuck::cast_slice(records));
        let packet = if let Some(layout) = stream.and_then(|m| m.layout.as_ref()) {
            let init = if records.is_empty() {
                vec![]
            } else {
                vec![(0, bytes.as_slice())]
            };
            Res(b
                .batch
                .import_buffer(layout, &init)
                .map_err(NativeError::Recording)?)
        } else {
            b.buffer(bytes)?
        };
        if let Some(m) = stream {
            // A retained partition map can be used immediately. A fresh map
            // must be assigned *after* the updated transforms are visible.
            let assignment = if compact {
                self.group(b, objects)?
            } else {
                packet
            };
            m.apply(self, b, [objects, packet, assignment, dst])?;
            if !self.map.regroup {
                return Ok(Some(dst));
            }
        }
        let groups = n.div_ceil(64);
        let mut kinds = vec![R::Buffer; 3];
        let mut slots = vec![
            (0, "packet", B::ReadBuffer),
            (1, "objects", B::ReadBuffer),
            (2, "output_records", B::ReadWriteBuffer),
        ];
        let mut args = vec![packet, objects, dst];
        let mut source = String::new();
        if partitioned {
            let indices = self.group(b, objects)?;
            source.push_str("#define PARTITIONED 1\n");
            kinds.push(R::Buffer);
            slots.push((3, "assignment", B::ReadBuffer));
            args.push(indices);
        }
        source.push_str(&with_writer(include_str!(
            "../../../../shaders/sampling/scene/prepare.hlsl"
        )));
        let pipeline = program(
            ShaderSources {
                hlsl: Some(source),
                metal: None,
            },
            "scene_prepare",
            [groups.min(65535) * 8, groups.div_ceil(65535) * 8],
            &kinds,
            slots,
        )
        .map_err(|e| invalid(&e.to_string()))?;
        b.record(&pipeline, &args)?;
        Ok(Some(dst))
    }
}

pub(super) fn with_writer(src: &str) -> String {
    src.replace(
        "// TI_INSTANCE_WRITER",
        include_str!("../../../../shaders/sampling/scene/record.hlsli"),
    )
}
