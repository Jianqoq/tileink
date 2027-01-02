//! Produce native build inputs from the resident object table. Only the small
//! address/flags stream crosses the bus, never a second array of transforms.
use super::super::gpu::program;
use super::{
    NativeError, NativeShaderBatch, NativeShaderResource as Res, QueryView, Result, invalid,
};
use crate::native::runtime::buffer::{Buffer, State};
use crate::{ShaderBindingKind as B, ShaderResourceKind as R, ShaderSources};
use std::{cell::Cell, rc::Rc};

// Static CLAS jobs share a destination and the same geometry descriptors.
// One lookup per 64 vertices keeps all lanes of a group on a single mesh.
// The first word is the group count, then one byte offset per group, then
// the six-word mesh records (including the first group for each mesh).
struct StaticGathers {
    groups: u32,
    next: u32,
    words: Vec<u32>,
}

impl StaticGathers {
    fn new(groups: u32) -> Self {
        let mut words = vec![0; 1 + groups as usize];
        words[0] = groups;
        Self {
            groups,
            next: 0,
            words,
        }
    }

    fn append(&mut self, header: [u32; 5]) -> Option<Vec<u32>> {
        let start = self.next;
        self.next += header[1].div_ceil(64);
        let offset = self.words.len() as u32 * 4;
        self.words[1 + start as usize..=self.next as usize].fill(offset);
        self.words.extend(header);
        self.words.push(start);
        (self.next == self.groups).then(|| std::mem::take(&mut self.words))
    }
}

impl QueryView {
    /// Number of templates built for this preparation. Shared placements count once.
    #[must_use]
    pub fn cluster_template_builds(&self) -> u64 {
        if self.stats.update == super::Update::Unchanged {
            return 0;
        }
        self.map.native.cluster_positions().map_or(0, |(p, _)| {
            p.slots
                .iter()
                .filter_map(|s| s.animation?.create)
                .map(|op| u64::from(op.count))
                .sum()
        })
    }

    /// Synchronous diagnostic, outside the render path. Read one indirect
    /// argument count per updated mesh, never the position or address arrays.
    /// # Errors
    /// The latest build must have been submitted on this device.
    pub fn read_cluster_updates(&self, device: &super::SamplingDevice) -> Result<u64> {
        if !self.map.adapter.same_device(&device.context.adapter) || !self.map.built.get() {
            return Err(invalid(
                "cluster statistics require a submitted scene on this device",
            ));
        }
        let Some((plan, _)) = self.map.native.cluster_positions() else {
            return Ok(0);
        };
        if self.stats.update == super::Update::Unchanged {
            return Ok(0);
        }
        let mut batch = NativeShaderBatch::new(&device.context);
        let kernel = program(
            ShaderSources {
                hlsl: Some(
                    "
ByteAddressBuffer packed : register(t0);
ByteAddressBuffer offset_bytes : register(t1);
RWByteAddressBuffer count : register(u2);
[numthreads(8,8,1)]
void cluster_counter(uint i : SV_GroupIndex) {
    if (i == 0) count.Store(0, packed.Load(offset_bytes.Load(0)));
}"
                    .into(),
                ),
                metal: None,
            },
            "cluster_counter",
            [1, 1],
            &[R::Buffer; 3],
            vec![
                (0, "packed", B::ReadBuffer),
                (1, "offset_bytes", B::ReadBuffer),
                (2, "count", B::ReadWriteBuffer),
            ],
        )
        .map_err(|e| invalid(&e.to_string()))?;
        let mut any = false;
        for slot in &plan.slots {
            let Some(a) = slot.animation else {
                continue;
            };
            let resident = self.map.native.bottom[slot.index]
                .animation
                .as_ref()
                .ok_or_else(|| invalid("missing cluster counter"))?;
            let packed = Res(batch
                .batch
                .read_buffer(&Buffer {
                    adapter: self.map.adapter.clone(),
                    state: Rc::clone(&resident.state),
                })
                .map_err(NativeError::Recording)?);
            let offset = batch.buffer(a.counter().to_le_bytes().to_vec())?;
            let output = super::paths::scratch(&mut batch, 4)?;
            batch.record(&kernel, &[packed, offset, output])?;
            batch
                .batch
                .readback(output.0)
                .map_err(NativeError::Recording)?;
            any = true;
        }
        if !any {
            return Ok(0);
        }
        let mut count = 0;
        for entry in batch.submit()?.readback()? {
            let bytes: [u8; 4] = entry
                .as_slice()
                .try_into()
                .map_err(|_| invalid("invalid cluster count"))?;
            count += u64::from(u32::from_le_bytes(bytes));
        }
        Ok(count)
    }

    // Vulkan can populate the BLAS input in-place without a pair of
    // image transitions per mesh. The build's existing memory barrier
    // publishes these writes to both the builder and hit reconstruction.
    #[cfg(feature = "vulkan")]
    fn prepare_poses(&self, b: &mut NativeShaderBatch) -> Result<()> {
        use crate::ShaderTextureFormat as F;
        for (slot, state) in self.map.native.pose_updates() {
            let pose = self.inputs[slot]
                .pose
                .as_ref()
                .ok_or_else(|| invalid("missing BLAS pose"))?;
            let [width, height] = pose.size;
            let image = b.import_texture(&pose.source.target(&b.context)?)?;
            let vertices = Buffer {
                adapter: self.map.adapter.clone(),
                state,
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
    ) -> Result<Vec<crate::native::runtime::compute::ResourceId>> {
        let Some((plan, allocation)) = self.map.native.cluster_positions() else {
            return Ok(Vec::new());
        };
        let mut inputs = Vec::new();
        let shared = if let Some(allocation) = allocation {
            let positions = Buffer {
                adapter: self.map.adapter.clone(),
                state: Rc::new(State {
                    allocation,
                    size: plan.vertex_bytes,
                    initialized: Cell::new(false),
                }),
            };
            let id = b
                .batch
                .overwrite_buffer(&positions)
                .map_err(NativeError::Recording)?;
            inputs.push(id);
            Some(Res(id))
        } else {
            None
        };
        let meshes = self.descriptors().meshes;
        let mut gathers = StaticGathers::new(
            plan.slots
                .iter()
                .filter(|job| job.animation.is_none() && job.position_offset.is_some())
                .map(|job| job.clas.data[6].div_ceil(64))
                .sum(),
        );
        for job in &plan.slots {
            let Some(offset) = job.position_offset else {
                continue;
            };
            let input = &self.inputs[job.index];
            let count = job.clas.data[6];
            let header = [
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
            let (dst, groups, info) = if let Some(a) = job.animation {
                let mut info = header.to_vec();
                let packed = self.map.native.bottom[job.index]
                    .animation
                    .as_ref()
                    .ok_or_else(|| invalid("missing persistent cluster positions"))?;
                let buffer = Buffer {
                    adapter: self.map.adapter.clone(),
                    state: Rc::clone(&packed.state),
                };
                // Only the two counts are reset. Previously built positions are read
                // on the same queue, without a host copy or a readback fence.
                let id = if let Some(offset) = a.records.filter(|_| a.initial) {
                    let records = job
                        .seeds
                        .get()
                        .ok_or_else(|| invalid("missing CLAS records"))?;
                    b.batch.seed_buffer(&buffer, offset as usize, records)
                } else if a.initial {
                    b.batch.overwrite_buffer(&buffer)
                } else {
                    b.batch
                        .import_buffer(&buffer, &[(a.counter() as usize, &[0; 8])])
                }
                .map_err(NativeError::Recording)?;
                inputs.push(id);
                info.extend([
                    input.ray_partition.as_ref().map_or(0, |p| p.ranges),
                    input.cluster_width * 3,
                    job.clas.count,
                    a.destinations,
                    a.args,
                    a.counter(),
                    u32::from(a.initial),
                ]);
                for addr in job.shader_addresses(packed) {
                    info.extend([addr as u32, (addr >> 32) as u32]);
                }
                info.extend([
                    job.clas_stride() as u32,
                    a.template_stride,
                    a.records.unwrap_or(0),
                ]);
                (Res(id), job.clas.count, info)
            } else {
                let Some(info) = gathers.append(header) else {
                    continue;
                };
                (
                    shared.ok_or_else(|| invalid("missing static cluster positions"))?,
                    gathers.groups,
                    info,
                )
            };
            let mut kinds = vec![R::Acceleration, R::Buffer, R::Buffer];
            let mut slots = vec![
                (30, "mesh_buffers", B::GeometryTable(meshes)),
                (0, "info", B::ReadBuffer),
                (1, "positions", B::ReadWriteBuffer),
            ];
            let mut args = vec![map, b.buffer(bytemuck::cast_slice(&info).to_vec())?, dst];
            let mut source = format!("#define TI_MESH_SLOTS {meshes}\n");
            if let Some(pose) = &input.pose {
                source.push_str("#define TI_CLUSTER_ANIMATION 1\n");
                if job.animation.is_some_and(|a| a.records.is_some()) {
                    source.push_str("#define TI_CLUSTER_DIRECT 1\n");
                }
                if cfg!(feature = "vulkan") && !pose.source.direct() {
                    source.push_str("#define TI_POSE_TEXTURE 1\n");
                    kinds.push(R::Texture(crate::ShaderTextureFormat::Rgba32Float));
                    slots.push((2, "pose_atlas", B::Texture));
                    args.push(b.import_texture(&pose.source.target(&b.context)?)?);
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
        Ok(inputs)
    }
    pub(super) fn prepare(&self, b: &mut NativeShaderBatch, objects: Res) -> Result<Option<Res>> {
        #[cfg(feature = "dx12")]
        if let Some(records) = self.map.native.organized_records() {
            let bytes = bytemuck::cast_slice(records);
            let dest = Buffer {
                adapter: self.map.adapter.clone(),
                state: Rc::new(State {
                    allocation: self.map.native.descriptors(),
                    size: u32::try_from(bytes.len())
                        .map_err(|_| invalid("scene build input too large"))?,
                    initialized: Cell::new(false),
                }),
            };
            return b
                .batch
                .import_buffer(&dest, &[(0, bytes)])
                .map(|r| Some(Res(r)))
                .map_err(NativeError::Recording);
        }
        #[cfg(feature = "vulkan")]
        self.prepare_poses(b)?;
        let records = &self.map.native.metadata;
        let stream = self.motion.as_ref();
        let moves = match &self.pending {
            super::update::Pending::Transforms(slots) => Some(slots.as_slice()),
            _ => None,
        };
        // An ordinary TLAS can consume the existing descriptors directly.
        // At revision wrap we must still clear per-instance dirty stamps.
        if (records.is_empty() && stream.is_none() && moves.is_none())
            || (self.placements_held()
                && stream.is_some_and(|s| s.layout.is_none())
                && self.revision != 0)
        {
            return Ok(None);
        }
        let partitioned = self.map.partition.is_some();
        let n = moves.map_or_else(
            || stream.map_or(records.len(), |_| self.capacity()),
            <[u32]>::len,
        ) as u32;
        let bytes = if partitioned {
            32 + n as usize * 104
        } else {
            self.map
                .groups
                .as_ref()
                .map_or_else(|| self.capacity(), |g| g.count)
                * 64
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
        let bytes = if let Some(slots) = moves {
            debug_assert!(records.is_empty() && !partitioned && stream.is_none());
            let mut packet = Vec::with_capacity(super::update::transform_bytes(slots.len()));
            packet.extend_from_slice(bytemuck::bytes_of(&[n, self.revision, 0, 0]));
            for &slot in slots {
                packet.extend_from_slice(bytemuck::bytes_of(&slot));
                let model = self.keys[slot as usize].model.transpose();
                packet.extend_from_slice(bytemuck::cast_slice(&model.as_ref()[..12]));
            }
            packet
        } else {
            let mut packet = Vec::with_capacity(16 + 16 * records.len());
            packet.extend_from_slice(bytemuck::bytes_of(&[n, u32::from(partitioned), 0, 0]));
            packet.extend_from_slice(bytemuck::cast_slice(records));
            packet
        };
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
        if moves.is_some() {
            slots[1].2 = B::ReadWriteBuffer;
            source.push_str("#define TRANSFORMS_ONLY 1\n");
        }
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

#[test]
fn static_gathers_keep_page_boundaries_and_partial_groups() {
    // A single mesh can span both dispatch dimensions. The last lane
    // of its partial group must never fetch the next mesh's indices.
    let groups = 65_536;
    let first = [6, 64 * groups - 1, 32, 0, 0];
    let second = [9, 65, 64, first[1] * 12, 192];
    let mut batch = StaticGathers::new(groups + 2);
    assert!(batch.append(first).is_none());
    let words = batch.append(second).expect("single gather batch");
    assert_eq!(words[0], groups + 2);
    assert_eq!(words.len(), 1 + (groups + 2) as usize + 12);
    for group in [0, 65_534, 65_535, 65_536, 65_537] {
        let record = (words[1 + group as usize] / 4) as usize;
        let (header, start) = if group < groups {
            (first, 0)
        } else {
            (second, groups)
        };
        assert_eq!(words[record..record + 5], header);
        assert_eq!(words[record + 5], start);
    }
}
