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
    pub(super) schedule: Rc<std::cell::Cell<super::schedule::Schedule>>,
    pub(super) output: std::cell::Cell<Option<usize>>,
    rows: NativeTexture,
    origin: Option<super::SceneOrigin>,
    dirty: Option<NativeTexture>,
    // During ordinary TLAS operation the last assignment can remain dormant.
    dormant: Option<u32>,
    pub(super) reuse_grouping: bool,
    header: Vec<u32>,
    pub(super) layout: Rc<Buffer>,
}
// ABI shared with animate.hlsl. Only rebuilds repopulate spare records.
#[repr(u32)]
enum Operation {
    Refit = 0,
    Rebuild = 1,
    Compact = 2,
    Regroup = 3,
}
impl QueryView {
    pub(in crate::native::scene3d::sampling) const fn resident_motion(&self) -> bool {
        self.motion.is_some()
    }
}

struct Plan {
    build: Build,
    schedule: Rc<std::cell::Cell<super::schedule::Schedule>>,
    dormant: Option<u32>,
    reuse_grouping: bool,
}

// Decide native layout and spatial-map validity together, before mutating the view.
fn plan(v: &QueryView, settings: super::BuildPolicy) -> Result<Plan> {
    let reuse = v.motion.is_some();
    let policy = settings.tlas;
    let automatic = policy.mode == super::TlasMode::Auto;
    let eligible = policy.select(v.keys.len(), v.capacity(), v.map.adapter.partition_limit())?;
    let schedule = v
        .motion
        .as_ref()
        .filter(|_| v.allocation.2 == policy)
        .map(|m| Rc::clone(&m.schedule))
        .unwrap_or_default();
    let (partition, drift) = if automatic {
        schedule.get().decide(
            eligible,
            v.map.partition.is_some(),
            v.keys.len() as u32,
            v.refits,
        )
    } else {
        (eligible, false)
    };
    // Slots are fixed in a resident stream. Every former partition still
    // fits even after movement. Regroup if locality has likely degraded.
    let previous = v.motion.as_ref().and_then(|m| m.dormant);
    let saved = v.map.partition.as_ref().map(|g| g.size).or(previous);
    let retain = automatic
        && eligible
        && !drift
        && v.map.assignment.is_some()
        && v.allocation.2 == policy
        && saved == Some(policy.group_size)
        && (schedule.get().sample.long_moves as usize) * 5 <= v.keys.len();
    // Rebuilding a native PTLAS at its age limit does not change slot
    // membership. Reuse the GPU mapping for local motion. Drift, policy
    // changes and the first assignment still require a spatial sort.
    let reuse_grouping = partition
        && retain
        && reuse
        && (v.map.partition.is_none() || schedule.get().sample.long_moves == 0);
    let same = v.map.partition.as_ref().map(|g| g.size) == partition.then_some(policy.group_size);
    let within_refit_limit = v.refits < settings.max_refits;
    let mut build = Build {
        resident: reuse,
        switchable: automatic && eligible,
        partition: None,
        reuse: Some(v.map.clone()),
        meshes: v.next_inputs(),
        instances: Vec::new(),
        count: v.capacity(),
        refit: same && !drift && within_refit_limit,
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
    Ok(Plan {
        build,
        schedule,
        dormant: (!partition && retain).then_some(policy.group_size),
        reuse_grouping,
    })
}

impl QueryCache {
    /// Select a dense, GPU-produced affine transform stream for the last submitted
    /// view. Three vertically stacked RGBA32F planes in hit-slot order, row major.
    /// Invalid or singular transforms preserve the last good placement. Calling
    /// scene.queries again returns ownership to the CPU scene.
    /// # Errors
    /// Missing baseline, incompatible device/format, pending build, or missing pose input.
    pub fn gpu_transforms(&mut self, rows: &NativeTexture) -> Result<&QueryView> {
        self.animate(rows, None, None)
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
        self.animate(rows, Some(slots), None)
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
        self.animate(rows, dirty, Some(origin))
    }
    fn animate(
        &mut self,
        rows: &NativeTexture,
        dirty: Option<&NativeTexture>,
        origin: Option<super::SceneOrigin>,
    ) -> Result<&QueryView> {
        let v = self
            .view
            .as_mut()
            .filter(|v| v.map.built.get())
            .ok_or_else(|| invalid("submit a scene before GPU animation"))?;
        let (w, h) = rows.size();
        let old = v.motion.as_ref().and_then(|m| m.origin);
        if old.is_some() && origin.is_none() {
            return Err(invalid(
                "resubmit local scene when leaving world coordinates",
            ));
        }
        let rebase = old != origin;
        let extra = origin.map(|o| o.constants(old)).transpose()?;
        let planes = if origin.is_some() { 4 } else { 3 };
        if !rows.context.adapter.same_device(&v.map.adapter)
            || rows.format != F::Rgba32Float
            || rows.array
            || !h.is_multiple_of(planes)
            || (w as usize) * (h as usize / planes as usize) < v.keys.len()
        {
            return Err(invalid("invalid affine stream extent or format"));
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
        let Plan {
            build,
            schedule,
            dormant,
            reuse_grouping,
        } = plan(v, self.policy)?;
        let partition = build.partition.is_some();
        let policy = self.policy.tlas;
        let automatic = policy.mode == super::TlasMode::Auto;
        let layout = if let Some(m) = &v.motion {
            Rc::clone(&m.layout)
        } else {
            Rc::new(
                Buffer::new(&v.map.adapter, 16 * (1 + v.capacity()))
                    .map_err(NativeError::Recording)?,
            )
        };
        let map = v
            .map
            .adapter
            .acceleration(&build)
            .map_err(NativeError::Recording)?;
        self.cursor = None;
        // A refit preserves native slot storage. A switched or rebuilt TLAS
        // needs every record, even unchanged slots and unused capacity.
        let operation = match (partition, build.refit) {
            (false, true) => Operation::Refit,
            (false, false) => Operation::Rebuild,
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
        v.stats = SceneStats::prepared(&map, &build, 4 * header.len());
        v.stats.upload_bytes += usize::from(automatic) * 16;
        let refreshed = build.meshes.iter().any(|m| m.refresh);
        v.inputs = build.meshes;
        for m in &mut v.inputs {
            m.refresh = false;
        }
        // A changed skeleton can affect instances absent from a transform list.
        let dirty =
            dirty.filter(|_| !rebase && build.refit && v.revision != u32::MAX && !refreshed);
        v.stats.instance_writes = dirty.map_or_else(
            || v.capacity(),
            |t| {
                let (w, h) = t.size();
                v.keys.len().min(w as usize * h as usize)
            },
        );
        v.stats.partitions_touched_upper_bound =
            map.partition.as_ref().map_or(0, |g| g.count as usize);
        v.allocation.2 = policy;
        v.motion = Some(Stream {
            output: std::cell::Cell::default(),
            schedule,
            rows: rows.clone(),
            origin,
            dirty: dirty.cloned(),
            dormant,
            reuse_grouping,
            header,
            layout,
        });
        v.map = map;
        v.refits = if build.refit { v.refits + 1 } else { 0 };
        v.revision = v.revision.wrapping_add(1);
        v.parent = (!rebase && v.revision != 0).then(|| Rc::downgrade(&v.identity));
        v.geometry_parent = (!rebase).then(|| Rc::downgrade(&v.identity));
        v.identity = Rc::new(());
        v.patches.clear();
        // Only the first submission of this snapshot clears the change bits.
        // No CPU readback is needed before the temporal pass.
        if v.endpoints != 0 {
            v.patches.push((12, vec![0; 4]));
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
        let input = b.import_texture(&self.rows)?;
        let groups = self
            .dirty
            .as_ref()
            .map_or_else(
                || v.capacity() as u32,
                |t| {
                    let (w, h) = t.size();
                    w * h
                },
            )
            .div_ceil(64);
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
        let mut args = vec![meta, input, objects, packet, assignment, output];
        let mut source = String::new();
        if v.allocation.2.mode == super::TlasMode::Auto {
            source.push_str("#define METRICS 1\n");
            let stats = b.buffer(vec![0; 16])?;
            self.output.set(Some(
                b.batch.readback(stats.0).map_err(NativeError::Recording)?,
            ));
            args.push(stats);
            kinds.push(R::Buffer);
            slots.push((6, "metrics", B::ReadWriteBuffer));
        }
        if v.endpoints != 0 {
            source.push_str("#define HISTORY_GATE 1\n");
        }
        if self.origin.is_some() {
            source.push_str("#define WORLD_STREAM 1\n");
        }
        if let Some(t) = &self.dirty {
            source.push_str("#define DIRTY 1\n");
            args.push(b.import_texture(t)?);
            kinds.push(R::Texture(F::Rgba32Float));
            slots.push((7, "dirty", B::Texture));
        }
        source.push_str(&super::prepare::with_writer(include_str!(
            "../../../../shaders/sampling/scene/animate.hlsl"
        )));
        let pipe = super::super::gpu::program(
            ShaderSources {
                hlsl: Some(source),
                metal: None,
            },
            "animate",
            [groups.min(65535) * 8, groups.div_ceil(65535) * 8],
            &kinds,
            slots,
        )
        .map_err(|e| invalid(&e.to_string()))?;
        b.record(&pipe, &args)
    }
}
