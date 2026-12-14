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
fn grid(count: u32) -> [u32; 3] {
    [count.min(65535), count.div_ceil(65535), 1]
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
    if pixels > u32::MAX as usize / 8 {
        return Err("visibility buffer exceeds 32-bit byte addressing".into());
    }
    let groups = [w.div_ceil(8), h.div_ceil(8), 1];
    let sizes = batch.buffer(bytemuck::bytes_of(&[w, h]).to_vec())?;
    let hits = batch.scratch(pixels * 8)?;
    programs.dispatch(
        batch,
        "reset_hits",
        groups,
        [8, 8, 1],
        &[(0, sizes), (7, hits)],
    )?;
    // Every instance still computes its own cut. A shared page table only
    // needs one bit per node, ORed across instances and cleared each frame.
    let mut meshes = FxHashMap::default();
    let mut requests = Vec::new();
    let mut bits = 0_u32;
    let mut instances = Vec::new();
    for d in &frame.draws {
        let (Some((base, double)), Some(s)) = (d.stream_base, d.mesh.stream()) else {
            continue;
        };
        let pages = &s.store;
        let key = std::ptr::from_ref(s);
        let ids = if let Some(&ids) = meshes.get(&key) {
            ids
        } else {
            let (image, addresses) = pages.upload(programs, batch, &s.atlas, stats)?;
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
                start,
                image,
                addresses,
                bind(&s.graph, bytemuck::cast_slice(&pages.graph))?,
                bind(&s.clusters, bytemuck::cast_slice(&pages.clusters))?,
            );
            stats.candidate_bytes += (pages.demands.len() * 4) as u64;
            meshes.insert(key, ids);
            ids
        };
        instances.push((d, pages, base, double, ids));
    }
    stats.page_feedback += bits as usize;
    let flags = if bits == 0 {
        batch.scratch(4)?
    } else {
        batch.buffer(vec![0; bits.div_ceil(32) as usize * 4])?
    };
    let mut draws = Vec::with_capacity(instances.len());
    for (d, pages, base, double, (start, image, addresses, graph, clusters)) in instances {
        let count = pages.clusters.len() as u32;
        let mut config = (frame.camera * d.model)
            .to_cols_array()
            .map(f32::to_bits)
            .to_vec();
        config.extend([
            w,
            h,
            tolerance.to_bits(),
            base,
            start,
            u32::from(d.sign < 0.),
            u32::from(double),
            count,
        ]);
        let params = batch.buffer(bytemuck::cast_slice(&config).to_vec())?;
        let cuts = batch.scratch(pages.demands.len() * 4)?;
        for level in pages.levels.iter().rev() {
            let phase = batch.buffer(bytemuck::bytes_of(level).to_vec())?;
            programs.dispatch(
                batch,
                "traverse",
                grid(level[1].div_ceil(64)),
                [64, 1, 1],
                &[
                    (0, params),
                    (1, graph),
                    (2, addresses),
                    (3, cuts),
                    (4, flags),
                    (8, phase),
                ],
            )?;
        }
        stats.meshlets += count as usize;
        draws.push((count, params, addresses, cuts, clusters, image));
    }
    for mode in 0..2_u32 {
        let phase = batch.buffer(mode.to_le_bytes().to_vec())?;
        for &(count, params, addresses, cuts, clusters, image) in &draws {
            programs.dispatch(
                batch,
                "raster",
                grid(count),
                [64, 1, 1],
                &[
                    (0, params),
                    (2, addresses),
                    (3, cuts),
                    (5, clusters),
                    (6, image),
                    (7, hits),
                    (8, phase),
                ],
            )?;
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
