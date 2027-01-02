//! A fixed-topology producer can drive instance transforms and pose streams together.
//! The GPU consumes new poses once per mesh, even for shared skeletons.
use super::{QueryCache, QueryView, Result, SceneStats, invalid};
use crate::native::runtime::{buffer::Buffer, ray::Build};
use crate::{
    NativeError, NativeShaderBatch, NativeShaderResource as Res, NativeTexture,
    ShaderBindingKind as B, ShaderResourceKind as R, ShaderSources, ShaderTextureFormat as F,
};
use std::rc::Rc;
pub(super) struct Stream {
    pub(super) reuse_dense: bool,
    rows: Option<NativeTexture>,
    origin: Option<super::SceneOrigin>,
    // Initial invalid rows have no split world translation yet.
    authored_origin: Option<super::SceneOrigin>,
    pub(super) world_positions: Option<Rc<Buffer>>,
    dirty: Option<Dirty>,
    header: Vec<u32>,
    pub(super) layout: Option<Rc<Buffer>>,
}
struct Dirty {
    slots: NativeTexture,
    // One bit per slot for each of the two most recent transform updates.
    // Bind only on sparse streams, independently of the UV corner metadata.
    words: Buffer,
    fresh: bool,
}
// ABI shared with animate.hlsl. Only rebuilds repopulate spare records.
#[repr(u32)]
enum Operation {
    Refit = 0,
    Rebuild = 1,
    Compact = 2,
    Regroup = 3,
    Dense = 4,
}
impl QueryView {
    pub(super) fn transform_bits(&self) -> Option<&Buffer> {
        self.motion.as_ref()?.dirty.as_ref().map(|d| &d.words)
    }

    // A regroup, origin change or revision wrap breaks the mask chain.
    pub(super) fn sparse_transform_parent(&self) -> Option<&std::rc::Weak<()>> {
        let stream = self.motion.as_ref()?;
        stream.dirty.as_ref()?;
        self.parent.as_ref().filter(|_| {
            stream.header[3] == self.revision
                && self.map.groups.is_none()
                && self.transform_count() == self.keys.len()
                && self.stats.instance_writes * 2 < self.keys.len()
        })
    }

    pub(super) fn dense_partition(&self) -> bool {
        self.motion
            .as_ref()
            .is_some_and(|m| m.header[2] == Operation::Dense as u32)
    }
    pub(super) fn placements_held(&self) -> bool {
        self.motion.as_ref().is_some_and(|s| s.rows.is_none())
    }
    pub(super) fn pose_changes(&self) -> &[u32] {
        self.motion
            .as_ref()
            .filter(|m| m.rows.is_none())
            .map_or(&self.host_pose_changes, |m| &m.header[4..])
    }
}

// Updates can change transforms and topology without changing the layout.
// A different layout is built only after an explicit policy change.
fn plan(v: &QueryView, settings: super::BuildPolicy, poses: bool) -> Result<Build> {
    let has_table = v.motion.as_ref().is_some_and(|m| m.layout.is_some());
    let policy = settings.tlas;
    let partition = policy.select(v.capacity(), v.map.adapter.partition_limit())?;
    let same = v.map.partition.as_ref().map(|g| g.size) == partition.then_some(policy.group_size);
    // Ordinary TLAS descriptors already hold every placement, including
    // spare slots. Posing refreshes each BLAS at the same device address.
    // A partition write or a placement change needs the full address table.
    let reuse = has_table || (poses && same && !partition);
    let (within_refit_limit, rebuild_meshes) = settings.refit_limits(v.refits, poses);
    let mut build = Build {
        #[cfg(feature = "dx12")]
        organization: None,
        groups: None,
        resident: reuse,
        rebuild_meshes,
        partition: None,
        reuse: Some(v.map.clone()),
        meshes: v.next_inputs(),
        instances: Vec::new(),
        count: v.capacity(),
        refit: same && within_refit_limit,
    };
    if !reuse {
        super::top::rebuild(&mut build, &v.keys, v.keys.len(), 0);
    }
    if build.refit {
        build.inherit_partitions();
    } else if partition {
        build.partition = Some(Rc::new(
            crate::native::runtime::ray::partition::Groups::new(v.capacity(), policy.group_size),
        ));
    }
    Ok(build)
}

impl QueryCache {
    /// Select a dense, GPU-produced affine transform stream for the last submitted
    /// view. Three vertically stacked RGBA32F planes in hit-slot order, row major.
    /// Invalid or singular transforms preserve the last good placement. Calling
    /// scene.queries again returns ownership to the CPU scene.
    /// # Errors
    /// Missing baseline, incompatible device/format, pending build, or missing pose input.
    pub fn gpu_transforms(&mut self, rows: &NativeTexture) -> Result<&QueryView> {
        self.animate(Some(rows), None, None)
    }
    /// Advance only GPU pose streams while holding previously submitted local
    /// transforms fixed. The GPU still invalidates history and refits bounds.
    /// # Errors
    /// Requires a submitted local scene. Use `gpu_world_transforms` for rebasing.
    pub fn gpu_poses(&mut self) -> Result<&QueryView> {
        self.animate(None, None, None)
    }
    /// Update from a GPU-produced list of dirty hit slots. Each RGBA32F texel's
    /// X is an integer slot, with negative values for padding. Duplicates and
    /// invalid indices are harmless. Rows remain authoritative for all slots:
    /// a full build, pose refresh or revision wrap can visit the entire stream.
    /// # Errors
    /// As for `gpu_transforms`, or a list from another device or format.
    pub fn gpu_dirty_transforms(
        &mut self,
        rows: &NativeTexture,
        slots: &NativeTexture,
    ) -> Result<&QueryView> {
        self.animate(Some(rows), Some(slots), None)
    }
    /// Consume resident high/low world transforms. Supply four planes in
    /// slot order (see [`super::SceneOrigin::world_rows`]). The first scene
    /// must use the same local origin. A cell change revisits every slot
    /// and invalidates temporal history, even with a sparse dirty list.
    /// # Errors
    /// Requires an initialized scene and valid device-owned textures.
    pub fn gpu_world_transforms(
        &mut self,
        rows: &NativeTexture,
        origin: super::SceneOrigin,
        dirty: Option<&NativeTexture>,
    ) -> Result<&QueryView> {
        self.animate(Some(rows), dirty, Some(origin))
    }
    fn animate(
        &mut self,
        rows: Option<&NativeTexture>,
        dirty: Option<&NativeTexture>,
        origin: Option<super::SceneOrigin>,
    ) -> Result<&QueryView> {
        let v = self
            .view
            .as_mut()
            .filter(|v| v.map.built.get())
            .ok_or_else(|| invalid("submit a scene before GPU animation"))?;
        let old = v.motion.as_ref().and_then(|m| m.origin);
        if old.is_some() && origin.is_none() {
            return Err(invalid(
                "resubmit local scene when leaving world coordinates",
            ));
        }
        let rebase = old != origin;
        let authored_origin = v.motion.as_ref().and_then(|m| m.authored_origin).or(origin);
        let extra = origin
            .map(|o| o.constants(authored_origin.unwrap_or(o), old.is_none()))
            .transpose()?;
        if let Some(rows) = rows {
            let (w, h) = rows.size();
            let planes = if origin.is_some() { 4 } else { 3 };
            if !rows.context.adapter.same_device(&v.map.adapter)
                || rows.format != F::Rgba32Float
                || rows.array
                || !h.is_multiple_of(planes)
                || (w as usize) * (h as usize / planes as usize) < v.keys.len()
            {
                return Err(invalid("invalid affine stream extent or format"));
            }
        }
        if dirty.is_some_and(|t| {
            t.array || t.format != F::Rgba32Float || !t.context.adapter.same_device(&v.map.adapter)
        }) {
            return Err(invalid(
                "expected a 2D RGBA32F dirty list on the scene device",
            ));
        }
        self.policy.validate()?;
        if self.policy.min_capacity > v.capacity() {
            return Err(invalid("resubmit scene when growing a resident stream"));
        }
        let build = plan(v, self.policy, rows.is_none())?;
        let partition = build.partition.is_some();
        let policy = self.policy.tlas;
        let hold = rows.is_none() && !partition && v.map.partition.is_none();
        let layout = if hold {
            None
        } else if let Some(l) = v.motion.as_ref().and_then(|m| m.layout.as_ref()) {
            Some(Rc::clone(l))
        } else {
            Some(Rc::new(
                Buffer::new(&v.map.adapter, 16 * (1 + v.capacity()))
                    .map_err(NativeError::Recording)?,
            ))
        };
        // Invalid producer data must survive any number of cell changes.
        // Keep split translations on the device, only for world streams.
        let world_positions = if origin.is_none() {
            None
        } else if let Some(buffer) = v.motion.as_ref().and_then(|m| m.world_positions.as_ref()) {
            Some(Rc::clone(buffer))
        } else {
            Some(Rc::new(
                Buffer::new(&v.map.adapter, 24 * v.keys.len().max(1))
                    .map_err(NativeError::Recording)?,
            ))
        };
        let map = v
            .map
            .adapter
            .acceleration(&build)
            .map_err(NativeError::Recording)?;
        let refreshed = build.meshes.iter().any(|m| m.refresh);
        // A changed skeleton can affect instances absent from a transform list.
        let dirty =
            dirty.filter(|_| !rebase && build.refit && v.revision != u32::MAX && !refreshed);
        let changed = if let Some(slots) = dirty {
            let prior = v.transform_bits();
            let words = if let Some(buffer) = prior {
                buffer.clone()
            } else {
                Buffer::new(&v.map.adapter, 8 * v.keys.len().max(1).div_ceil(32))
                    .map_err(NativeError::Recording)?
            };
            Some(Dirty {
                slots: slots.clone(),
                words,
                fresh: prior.is_none(),
            })
        } else {
            None
        };
        self.cursor = None;
        // Mode selects descriptor writes. Even a full rebuild consumes retained
        // ordinary descriptors when neither transforms nor addresses changed.
        // Pose versions are per mesh. An accurate population estimate
        // costs O(meshes) regardless of the number of instances. If almost
        // every active slot changed, emit in slot order without atomics.
        let dense = rows.is_none()
            && partition
            && build.refit
            && !map.regroup
            && !v.keys.is_empty()
            && build
                .meshes
                .iter()
                .zip(&v.references)
                .filter(|(m, _)| m.refresh)
                .map(|(_, count)| *count)
                .sum::<usize>()
                >= v.keys.len() - v.keys.len() / 16;
        // Reissue the entire WRITE_INSTANCE list on consecutive dense
        // pose refits. The BLAS addresses, placements and partition IDs
        // are unchanged. A compact update destroys that ordering.
        let reuse_dense = dense
            && v.dense_partition()
            && v.revision != u32::MAX
            && map.native.metadata.is_empty();
        let operation = match (partition, hold || build.refit) {
            (false, true) => Operation::Refit,
            (false, false) => Operation::Rebuild,
            (true, true) if dense => Operation::Dense,
            (true, true) => Operation::Compact,
            (true, false) => Operation::Regroup,
        };
        let mut header = vec![
            v.keys.len() as u32,
            v.capacity() as u32,
            operation as u32,
            v.revision.wrapping_add(1),
        ];
        if let Some(words) = extra {
            header.extend(words);
        }
        if build.meshes.iter().any(|m| m.pose.is_some()) {
            header.extend(build.meshes.iter().map(|m| u32::from(m.refresh)));
        }
        // The animation header stays on the host when we retain descriptors.
        let dispatch_bytes = if (hold || reuse_dense) && v.revision != u32::MAX {
            0
        } else {
            4 * header.len()
        };
        v.stats = SceneStats::prepared(&map, &build, dispatch_bytes);
        v.inputs = build.meshes;
        for m in &mut v.inputs {
            m.refresh = false;
        }
        v.stats.instance_writes = if hold || reuse_dense {
            0
        } else if dense {
            v.keys.len()
        } else {
            dirty.map_or_else(
                || v.capacity(),
                |t| {
                    let (w, h) = t.size();
                    v.keys.len().min(w as usize * h as usize)
                },
            )
        };
        v.stats.partitions_touched_upper_bound =
            map.partition.as_ref().map_or(0, |g| g.count as usize);
        v.allocation.2 = policy;
        v.host_pose_changes.clear();
        v.motion = Some(Stream {
            reuse_dense,
            world_positions,
            authored_origin,
            rows: rows.cloned(),
            origin,
            dirty: changed,
            header,
            layout,
        });
        v.map = map;
        v.refits = if build.refit { v.refits + 1 } else { 0 };
        v.revision = v.revision.wrapping_add(1);
        v.parent = (!rebase && v.revision != 0).then(|| Rc::downgrade(&v.identity));
        v.streamed_rows = None;
        v.geometry_parent = (!rebase).then(|| Rc::downgrade(&v.identity));
        v.identity = Rc::new(());
        if !hold || rebase {
            v.transform_revision = Rc::downgrade(&v.identity);
        }
        v.pending = super::update::Pending::None;
        // Poses already have a per-mesh version for BLAS refresh. Fold those
        // flags once instead of marking every instance. Endpoint edits (2)
        // invalidate reuse, which subsumes visibility replay (1). Transform
        // streams still OR their changes into this word on the GPU.
        if v.endpoints != 0 {
            let changes = v
                .pose_changes()
                .iter()
                .zip(&v.endpoint_meshes)
                .map(|(&changed, &endpoint)| changed << u32::from(endpoint))
                .max()
                .unwrap_or(0);
            v.pending = super::update::Pending::Rows(vec![(12, changes.to_ne_bytes().to_vec())]);
            v.stats.upload_bytes += 4;
        }
        Ok(v)
    }
}
impl Stream {
    pub(super) fn apply(
        &self,
        v: &QueryView,
        b: &mut NativeShaderBatch,
        [objects, packet, assignment, output]: [Res; 4],
    ) -> Result<()> {
        let meta = b.buffer(bytemuck::cast_slice(&self.header).to_vec())?;
        let groups = self
            .dirty
            .as_ref()
            .map_or_else(
                || {
                    if self.header[2] == Operation::Rebuild as u32 {
                        v.capacity() as u32
                    } else {
                        v.keys.len().max(1) as u32
                    }
                },
                |t| {
                    let (w, h) = t.slots.size();
                    w * h
                },
            )
            .div_ceil(64);
        let mut args = vec![meta];
        if let Some(rows) = &self.rows {
            args.push(b.import_texture(rows)?);
        }
        args.extend([objects, packet, assignment, output]);
        if let Some(dirty) = &self.dirty {
            args.push(b.import_texture(&dirty.slots)?);
        }
        if let Some(buffer) = &self.world_positions {
            // The first world frame always visits all slots, including
            // invalid producers. Sparse lists are legal only thereafter.
            let resource = if self.header[7] != 0 {
                b.batch.overwrite_buffer(buffer)
            } else {
                b.batch.import_buffer(buffer, &[])
            };
            args.push(Res(resource.map_err(NativeError::Recording)?));
        }
        if let Some(dirty) = &self.dirty {
            let mask = if dirty.fresh {
                b.batch.overwrite_buffer(&dirty.words)
            } else {
                b.batch.import_buffer(&dirty.words, &[])
            };
            let mask = Res(mask.map_err(NativeError::Recording)?);
            let size = v.keys.len().max(1).div_ceil(32) as u32;
            b.record(&advance_mask(size, dirty.fresh)?, &[mask])?;
            args.push(mask);
        }
        let stream = match (
            self.rows.is_some(),
            self.world_positions.is_some(),
            self.dirty.is_some(),
        ) {
            (false, _, _) => TransformStream::Poses,
            (_, true, true) => TransformStream::WorldDirty,
            (_, true, false) => TransformStream::World,
            (_, false, true) => TransformStream::LocalDirty,
            (_, false, false) => TransformStream::Local,
        };
        let pipe = pipeline(groups, v.endpoints != 0, stream)?;
        b.record(&pipe, &args)
    }
}

fn advance_mask(words: u32, fresh: bool) -> Result<crate::ShaderPipeline> {
    let source = include_str!("../../../../shaders/sampling/scene/advance_mask.hlsl");
    super::super::gpu::program(
        ShaderSources {
            hlsl: Some(if fresh {
                format!("#define FIRST_MASK 1\n{source}")
            } else {
                source.into()
            }),
            metal: None,
        },
        "advance_mask",
        [words.div_ceil(64) * 8, 8],
        &[R::Buffer],
        vec![(0, "changed", B::ReadWriteBuffer)],
    )
    .map_err(|e| invalid(&e.to_string()))
}

/// Descriptor variants a caller can request during scene loading.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TransformStream {
    Poses,
    Local,
    LocalDirty,
    World,
    WorldDirty,
}

fn pipeline(groups: u32, gate: bool, stream: TransformStream) -> Result<crate::ShaderPipeline> {
    let dirty = matches!(
        stream,
        TransformStream::LocalDirty | TransformStream::WorldDirty
    );
    let world = matches!(stream, TransformStream::World | TransformStream::WorldDirty);
    let poses = stream == TransformStream::Poses;
    let mut kinds = vec![
        R::Buffer,
        R::Texture(F::Rgba32Float),
        R::Buffer,
        R::Buffer,
        R::Buffer,
        R::Buffer,
    ];
    let mut slots = vec![
        (0, "config", B::ReadBuffer),
        (1, "rows", B::Texture),
        (2, "table", B::ReadWriteBuffer),
        (3, "packet", B::ReadBuffer),
        (4, "assignment", B::ReadBuffer),
        (5, "output_records", B::ReadWriteBuffer),
    ];

    let mut source = String::new();
    if poses {
        kinds.remove(1);
        slots.remove(1);
        source.push_str("#define POSES_ONLY 1\n");
    }
    if gate && !poses {
        source.push_str("#define HISTORY_GATE 1\n");
    }

    if dirty {
        source.push_str("#define DIRTY 1\n");

        kinds.push(R::Texture(F::Rgba32Float));
        slots.push((7, "dirty", B::Texture));
    }
    if world {
        source.push_str("#define WORLD_STREAM 1\n");

        kinds.push(R::Buffer);
        slots.push((8, "world_positions", B::ReadWriteBuffer));
    }
    if dirty {
        kinds.push(R::Buffer);
        slots.push((9, "changed", B::ReadWriteBuffer));
    }
    source.push_str(&super::prepare::with_writer(include_str!(
        "../../../../shaders/sampling/scene/animate.hlsl"
    )));
    super::super::gpu::program(
        ShaderSources {
            hlsl: Some(source),
            metal: None,
        },
        "animate",
        [groups.min(65535) * 8, groups.div_ceil(65535) * 8],
        &kinds,
        slots,
    )
    .map_err(|e| invalid(&e.to_string()))
}
