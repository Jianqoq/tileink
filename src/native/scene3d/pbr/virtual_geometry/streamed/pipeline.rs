//! Submit coarse-to-fine traversal and two deterministic 32-bit atomic
//! reductions. The second phase breaks equal-depth ties across instances.
//! No 64-bit image atomics or vendor-specific wave intrinsics required.
use super::{ComputeBatch, Feedback, Frame, NativeTexture, Recording, ResourceId, SceneStats};
use crate::{
    ShaderBinding, ShaderBindingKind as B, ShaderDispatch, ShaderKernel, ShaderPass,
    ShaderPipeline, ShaderResource, ShaderResourceKind as R, ShaderSources,
    ShaderTextureFormat as F, native::runtime::program_shader::pipeline::record_bindings,
};
use rustc_hash::FxHashMap;
const FLOAT: F = F::Rgba32Float;
const LAYOUT: [(&str, B); 10] = [
    ("config", B::ReadBuffer),
    ("graph", B::ReadBuffer),
    ("pages", B::ReadBuffer),
    ("cuts", B::ReadWriteBuffer),
    ("requests", B::ReadWriteBuffer),
    ("clusters", B::ReadBuffer),
    ("geometry", B::Texture),
    ("winners", B::ReadWriteBuffer),
    ("phase", B::ReadBuffer),
    ("visibility", B::WriteTexture(FLOAT)),
];
// Each named kernel has a single binding layout. Keep compiled source
// identities across frames without retaining any batch-local resource IDs.
#[derive(Default)]
pub(in crate::native::scene3d::pbr) struct Programs {
    cache: std::cell::RefCell<FxHashMap<(&'static str, [u32; 3]), ShaderPipeline>>,
}
impl Programs {
    pub(super) fn clear(
        &self,
        batch: &mut ComputeBatch,
        image: ResourceId,
        rows: u32,
    ) -> Recording<()> {
        self.dispatch(
            batch,
            "clear_pages",
            [super::WIDTH / 8, rows.div_ceil(8), 1],
            [8, 8, 1],
            &[(9, image)],
        )
    }
    fn dispatch(
        &self,
        batch: &mut ComputeBatch,
        entry: &'static str,
        groups: [u32; 3],
        tile: [u32; 3],
        args: &[(u32, ResourceId)],
    ) -> Recording<()> {
        let ids = args.iter().map(|&(_, id)| id).collect::<Vec<_>>();
        let mut cache = self.cache.borrow_mut();
        if let Some(graph) = cache.get(&(entry, groups)) {
            return record_bindings(batch, graph, &ids);
        }
        // Bound storage even when many different assets pass through a viewport.
        if cache.len() >= 64 {
            cache.clear();
        }
        let source = concat!(
            include_str!("../../../../../shaders/projected.hlsli"),
            "\n",
            include_str!("../../../../../shaders/stream_math.hlsli"),
            "\n",
            include_str!("../../../../../shaders/streamed.hlsl")
        );
        let kernel = ShaderKernel::new(
            ShaderSources {
                hlsl: Some(source.into()),
                metal: None,
            },
            entry,
            tile,
            args.iter()
                .map(|&(slot, _)| {
                    let (name, kind) = LAYOUT[slot as usize];
                    ShaderBinding {
                        slot,
                        name: name.into(),
                        kind,
                    }
                })
                .collect(),
        )?;
        let pass = ShaderPass {
            kernel,
            bindings: args
                .iter()
                .enumerate()
                .map(|(i, &(slot, _))| (slot, i))
                .collect(),
            dispatch: ShaderDispatch::Groups(groups),
        };
        let graph = ShaderPipeline::new(
            args.iter()
                .enumerate()
                .map(|(index, &(slot, _))| ShaderResource::External {
                    index,
                    kind: if slot == 6 || slot == 9 {
                        R::Texture(FLOAT)
                    } else {
                        R::Buffer
                    },
                })
                .collect(),
            vec![pass],
        )?;
        record_bindings(batch, &graph, &ids)?;
        cache.insert((entry, groups), graph);
        Ok(())
    }
}
// Traverse the same unjittered frustum at every level. Compute its first
// two rows once per instance, leaving the original matrix for rasterization.
fn guarded_axis(axis: glam::Vec4, w: glam::Vec4, jitter: f32, extent: u32) -> glam::Vec4 {
    let n = extent as f32;
    (axis * n - w * (2. * jitter)) / (n + 2.)
}
const fn instance_limit(storage: u32, dispatch: u32, cut_bytes: usize) -> usize {
    let width = size_of::<[u32; 36]>();
    let row = if cut_bytes > width { cut_bytes } else { width };
    let limit = if dispatch < 65535 {
        dispatch as usize
    } else {
        65535
    };
    let storage = storage as usize / row;
    if storage < limit { storage } else { limit }
}
#[test]
fn cut_is_independent_of_jitter_and_preserves_a_guard_pixel() {
    let width = 512;
    for dx in [-0.46875, 0., 0.46875] {
        let axis = glam::Vec4::X + glam::Vec4::W * (2. * dx / width as f32);
        let fixed = guarded_axis(axis, glam::Vec4::W, dx, width);
        assert_eq!(fixed, glam::Vec4::X * (512. / 514.));
    }
}
#[test]
fn split_instance_tables_at_both_device_limits() {
    assert_eq!(instance_limit(143, 16, 4), 0);
    assert_eq!(instance_limit(288, 16, 4), 2);
    assert_eq!(instance_limit(1024, 16, 512), 2);
    assert_eq!(instance_limit(1024, 3, 4), 3);
}
#[test]
fn lod_stagger_is_stable_and_never_exceeds_the_error_budget() {
    assert_eq!(instance_error(0, 1.), 1.);
    let mut bins = [false; 8];
    for id in 1..=1024 {
        let e = instance_error(id, 2.);
        assert!((1.8..=2.).contains(&e));
        assert_eq!(e, instance_error(id, 2.));
        bins[(((2. - e) * 40.) as usize).min(7)] = true;
    }
    assert!(bins.into_iter().all(|v| v));
}

/// Dense stands of identical trees would otherwise change their entire
/// silhouette together. Keep the variation view-independent, respect the
/// authored upper bound and leave anonymous draws at their exact threshold.
fn instance_error(id: u64, limit: f32) -> f32 {
    let row = id.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 56;
    limit * (1. - row as f32 * (0.1 / 256.))
}
// Match the shared cut size in streamed.hlsl. Wider DAGs still need
// a device-wide dependency between dispatches.
fn local_levels(levels: &[[u32; 2]], count: usize) -> Option<Vec<[u32; 2]>> {
    (count <= 256 && levels.len() > 1).then(|| levels.iter().rev().copied().collect())
}
#[test]
fn local_dag_preserves_parent_order_and_storage_bounds() {
    let dag = [[0, 191], [191, 64], [255, 1]];
    assert_eq!(
        local_levels(&dag, 256).unwrap(),
        [[255, 1], [191, 64], [0, 191]]
    );
    assert!(local_levels(&[[0, 256], [256, 1]], 257).is_none());
    assert!(local_levels(&[[0, 1]], 1).is_none());
}
fn grid(count: u32, instances: u32) -> [u32; 3] {
    [count.min(65535), count.div_ceil(65535), instances]
}
pub(super) fn record(
    batch: &mut ComputeBatch,
    frame: &Frame<'_>,
    target: &NativeTexture,
    tolerance: f32,
    tick: u64,
    stats: &mut SceneStats,
) -> Recording<Option<Feedback>> {
    let [w, h] = frame.targets.size;
    let programs = &frame.targets.stream_programs;
    let pixels = w as usize * h as usize;
    let count_samples = frame.table[0][15][3] == crate::scene3d::DebugView::Overdraw as u32 as f32;
    let stride = if count_samples { 12 } else { 8 };
    if pixels > u32::MAX as usize / stride {
        return Err("visibility buffer exceeds 32-bit byte addressing".into());
    }
    let groups = [w.div_ceil(8), h.div_ceil(8), 1];
    let sizes = batch.buffer(bytemuck::bytes_of(&[w, h, u32::from(count_samples)]).to_vec())?;
    let hits = batch.scratch(pixels * stride)?;
    programs.dispatch(
        batch,
        "reset_hits",
        groups,
        [8, 8, 1],
        &[(0, sizes), (7, hits)],
    )?;
    // Every instance still computes its own cut. A shared page table only
    // needs one bit per node, ORed across instances and cleared each frame.
    frame.ctx.geometry_pool.prepare(
        frame.ctx,
        frame
            .draws
            .iter()
            .filter(|d| d.stream_base.is_some())
            .filter_map(|d| d.mesh.stream()),
    )?;
    let mut meshes = FxHashMap::default();
    let mut requests = Vec::new();
    let mut bits = 0_u32;
    // One instance table per shared mesh. The virtual base remains the
    // original draw's address, so grouping cannot change equal-depth ties.
    let mut instances = Vec::<Vec<[u32; 36]>>::new();
    for d in &frame.draws {
        let (Some((base, double)), Some(s)) = (d.stream_base, d.mesh.stream()) else {
            continue;
        };
        let pages = &s.store;
        let key = std::rc::Rc::as_ptr(s);
        let ids = if let Some(&ids) = meshes.get(&key) {
            ids
        } else {
            let (image, addresses) = pages.upload(programs, batch, &*s.atlas()?, stats)?;
            let mut bind = |buffer: &crate::native::runtime::buffer::Buffer, data: &[u8]| {
                stats.resident_bytes += data.len() as u64;
                if buffer.state.initialized.get() {
                    batch.import_buffer(buffer, &[])
                } else {
                    stats.candidate_bytes += data.len() as u64;
                    batch.import_buffer(buffer, &[(0, data)])
                }
            };
            let start = if pages.needs_feedback() {
                let start = bits;
                bits = bits
                    .checked_add(u32::try_from(pages.demands.len())?)
                    .ok_or("streamed feedback exceeds 32-bit bit offsets")?;
                requests.push(std::rc::Rc::clone(&pages.demands));
                start
            } else {
                u32::MAX
            };
            let ids = (
                instances.len(),
                pages,
                start,
                image,
                addresses,
                bind(&s.graph, bytemuck::cast_slice(&pages.graph))?,
                bind(&s.clusters, bytemuck::cast_slice(&pages.clusters))?,
            );
            stats.candidate_bytes += (pages.demands.len() * 4) as u64;
            meshes.insert(key, ids);
            instances.push(Vec::new());
            ids
        };
        let (index, _, start, ..) = ids;
        let mut row = [0u32; 36];
        let clip = frame.camera * d.model;
        row[..16].copy_from_slice(&clip.to_cols_array().map(f32::to_bits));
        row[16..26].copy_from_slice(&[
            w,
            h,
            instance_error(d.motion_id, tolerance).to_bits(),
            base,
            start,
            u32::from(d.sign < 0.),
            u32::from(double),
            pages.clusters.len() as u32,
            u32::from(count_samples),
            pages.demands.len() as u32,
        ]);
        row[26] = pages.resident_groups().unwrap_or(0);
        let [x, y] = frame.lod_jitter;
        if x != 0. || y != 0. {
            row[27] = 1;
            row[28..32].copy_from_slice(
                &guarded_axis(clip.row(0), clip.row(3), x, w)
                    .to_array()
                    .map(f32::to_bits),
            );
            row[32..36].copy_from_slice(
                &guarded_axis(clip.row(1), clip.row(3), -y, h)
                    .to_array()
                    .map(f32::to_bits),
            );
        }
        instances[index].push(row);
    }
    stats.page_feedback += bits as usize;
    let flags = if bits == 0 {
        batch.scratch(4)?
    } else {
        batch.buffer(vec![0; bits.div_ceil(32) as usize * 4])?
    };
    let mut draws = Vec::with_capacity(instances.len());
    let limits = frame.ctx.adapter.limits();
    for (index, pages, _, image, addresses, graph, clusters) in meshes.into_values() {
        let count = pages.clusters.len() as u32;
        let cut_bytes = pages.demands.len() * 4;
        let group_size = instance_limit(
            limits.storage_buffer_bytes,
            limits.dispatch_dimension,
            cut_bytes,
        );
        if group_size == 0 {
            return Err("streamed instance exceeds device limits".into());
        }
        for rows in instances[index].chunks(group_size) {
            let n = rows.len() as u32;
            let params = batch.buffer(bytemuck::cast_slice(rows).to_vec())?;
            let cuts = batch.scratch(cut_bytes * rows.len())?;
            let mut traverse = |entry, groups, levels: &[[u32; 2]]| -> Recording<()> {
                let phase = batch.buffer(bytemuck::cast_slice(levels).to_vec())?;
                programs.dispatch(
                    batch,
                    entry,
                    grid(groups, n),
                    [64, 1, 1],
                    &[
                        (0, params),
                        (1, graph),
                        (2, addresses),
                        (3, cuts),
                        (4, flags),
                        (8, phase),
                    ],
                )
            };
            if let Some(levels) = local_levels(&pages.levels, pages.demands.len()) {
                traverse("traverse_local", 1, &levels)?;
            } else {
                for level in pages.levels.iter().rev() {
                    traverse(
                        "traverse",
                        level[1].div_ceil(64),
                        std::slice::from_ref(level),
                    )?;
                }
            }
            stats.streamed_batches += 1;
            stats.meshlets += count as usize * rows.len();
            draws.push((
                pages.resident_groups(),
                count,
                n,
                params,
                addresses,
                cuts,
                clusters,
                image,
            ));
        }
    }
    for mode in 0..2_u32 {
        let phase = batch.buffer(mode.to_le_bytes().to_vec())?;
        for &(groups, count, n, params, addresses, cuts, clusters, image) in &draws {
            let args = [
                (0, params),
                (2, addresses),
                (3, cuts),
                (5, clusters),
                (6, image),
                (7, hits),
                (8, phase),
            ];
            if let Some(groups) = groups {
                programs.dispatch(batch, "raster_pages", grid(groups, n), [64, 1, 1], &args)?;
            } else {
                programs.dispatch(
                    batch,
                    "raster",
                    grid(count, n),
                    [64, 1, 1],
                    &[
                        (0, params),
                        (3, cuts),
                        (5, clusters),
                        (6, image),
                        (7, hits),
                        (8, phase),
                    ],
                )?;
            }
        }
    }
    let output = batch.import_texture_inner(target, false)?;
    programs.dispatch(
        batch,
        "publish",
        groups,
        [8, 8, 1],
        &[(0, sizes), (7, hits), (9, output)],
    )?;
    if bits == 0 {
        return Ok(None);
    }
    Ok(Some(Feedback::Packed {
        output: batch.readback(flags)?,
        tick,
        meshes: requests,
    }))
}
