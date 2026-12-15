//! Retain model-space records across frames and projections. Resource
//! bindings stay CPU-owned. The GPU selects LODs and compacts only within a
//! contiguous binding run, preserving the order of equal-depth fragments.
use super::{ComputeBatch, Draw, Frame, Mesh, NativeContext, Scene, Stage, graphics};
use crate::native::runtime::{
    buffer::Buffer, compute::ResourceId, program_shader::pipeline::record_bindings,
};
use crate::scene3d::SceneStats;
use graphics::{INDEXED_ARGS_BYTES, INSTANCE_BYTES, WINDOW};
use std::{cell::Cell, ops::Range, rc::Rc};
type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;
type Candidate = [[u32; 4]; 11];
const CANDIDATE: usize = size_of::<Candidate>();
const OUTPUT: usize = INSTANCE_BYTES + INDEXED_ARGS_BYTES;
pub(super) mod pipeline;

const fn enabled(count: usize, storage: u32, dispatch: u32, projections: usize) -> bool {
    let groups = count.div_ceil(WINDOW);
    cfg!(any(feature = "dx12", feature = "vulkan"))
        && count > 0
        && projections > 0
        && projections <= dispatch as usize
        && groups <= dispatch as usize
        && groups <= storage as usize / (WINDOW * CANDIDATE)
        && groups <= storage as usize / (WINDOW * OUTPUT) / projections
}
pub(super) fn capacity(
    scene: &Scene<'_>,
    storage: u32,
    dispatch: u32,
    minimum: usize,
    projections: usize,
) -> Option<usize> {
    if scene.instances.len() < minimum {
        return None;
    }
    let mut count = scene.instances.len();
    if scene.max_error_pixels > 0. {
        for i in scene.instances {
            if i.geometry.stream.is_none() {
                count = count.checked_add(i.geometry.levels.len())?;
            }
        }
    }
    enabled(count, storage, dispatch, projections).then(|| count.next_multiple_of(WINDOW))
}

#[derive(Default)]
pub(in crate::native::scene3d) struct Cache {
    device: Option<Buffer>,
    prior: Vec<Candidate>,
    accepted: Cell<Option<Rc<Cell<bool>>>>,
}
struct Segment<'a> {
    mesh: &'a Mesh,
    span: Range<u32>,
    source: usize,
}
pub(super) struct Plan<'a> {
    cache: &'a Cache,
    segments: Vec<Segment<'a>>,
    changes: Vec<Range<usize>>,
    tolerance: f32,
    hierarchical_z: bool,
    shadows: bool,
    pub(super) mixed: bool,
}
impl Cache {
    pub(super) fn prepare<'a>(
        &'a mut self,
        ctx: &NativeContext,
        scene: &'a Scene<'_>,
        draws: &[Draw<'a>],
        mut capacity: usize,
        stats: &mut SceneStats,
    ) -> Result<Plan<'a>> {
        // The argument block starts after the *ordinary* instance windows.
        // Reserving slots for page draws would shift this boundary on GPU.
        let mixed = draws.iter().any(Draw::virtualized);
        if mixed {
            capacity = scene
                .instances
                .iter()
                .zip(draws)
                .filter(|(_, d)| !d.virtualized())
                .map(|(i, d)| {
                    1 + if scene.max_error_pixels > 0. && d.stream.is_none() {
                        i.geometry.levels.len()
                    } else {
                        0
                    }
                })
                .sum::<usize>()
                .next_multiple_of(WINDOW);
        }
        // If recording failed after changing the CPU copy, the next submission
        // must restore the entire buffer. An accepted upload is queue-ordered.
        let full = self.prior.len() != capacity || !self.accepted.take().is_some_and(|v| v.get());
        if self.prior.len() != capacity {
            self.device = Some(Buffer::new(&ctx.adapter, capacity * CANDIDATE)?);
            self.prior.resize(capacity, [[0; 4]; 11]);
        }
        self.accepted.set(None);
        let mut changes = vec![];
        let mut segments: Vec<Segment<'_>> = vec![];
        let mut n = 0usize;
        let mut boundary = 0;
        for (slot, (instance, d)) in scene.instances.iter().zip(draws).enumerate() {
            if d.virtualized() {
                boundary = n;
                continue;
            }
            let chain = instance.geometry;
            let levels = if scene.max_error_pixels > 0. && d.stream.is_none() {
                chain.levels.as_slice()
            } else {
                &[]
            };
            stats.lod_candidates += levels.len();
            let [lo, hi] = chain.bounds.extents();
            for level in 0..=levels.len() {
                let (mesh, error) = if level == 0 {
                    (d.mesh, 0.)
                } else {
                    levels[level - 1]
                };
                let next = levels.get(level).map_or(0., |v| v.1);
                let mut row = [[0; 4]; 11];
                row[..4].copy_from_slice(&d.model.to_cols_array_2d().map(|v| v.map(f32::to_bits)));
                row[4..7].copy_from_slice(&d.basis.map(|v| v.map(f32::to_bits)));
                let sign = if d.stream.is_some() {
                    2. * d.sign
                } else {
                    d.sign
                };
                row[7] = [
                    ((d.index + 1) as f32).to_bits(),
                    0,
                    sign.to_bits(),
                    ((slot + 1) as f32).to_bits(),
                ];
                row[8] = [lo[0].to_bits(), lo[1].to_bits(), lo[2].to_bits(), 0];
                row[9] = [
                    hi[0].to_bits(),
                    hi[1].to_bits(),
                    hi[2].to_bits(),
                    mesh.count,
                ];
                let m = &scene.materials[d.index];
                // Share a compact material class with the layered passes.
                // Keep original slots intact for the motion table.
                let flags = u32::from(m.blend) | (u32::from(m.transmission > 0.) << 1);
                row[10] = [
                    error.to_bits(),
                    next.to_bits(),
                    flags,
                    chain.error_axis as u32,
                ];
                if n != boundary
                    && !n.is_multiple_of(WINDOW)
                    && let Some(s) = segments.last_mut()
                    && std::ptr::eq(s.mesh, mesh)
                    && draws[s.source].atlas == d.atlas
                    && same(draws[s.source].stream, d.stream)
                    && same(draws[s.source].previous, d.previous)
                {
                    s.span.end += 1;
                } else {
                    segments.push(Segment {
                        mesh,
                        source: slot,
                        span: n as u32..n as u32 + 1,
                    });
                }
                // Run endpoints are finalized after the last contiguous mesh.
                // Keep the previous span word until then to detect topology changes.
                row[8][3] = self.prior[n][8][3];
                if full || row != self.prior[n] {
                    self.prior[n] = row;
                    if !full {
                        mark(&mut changes, n);
                    }
                }
                n += 1;
            }
        }
        let mut topology = false;
        for seg in &segments {
            let a = seg.span.start as usize;
            let b = seg.span.end as usize;
            let word = ((a % WINDOW) | (((b - 1) % WINDOW) << 8)) as u32;
            for record in &mut self.prior[a..b] {
                topology |= record[8][3] != word;
                record[8][3] = word;
            }
        }
        for record in &mut self.prior[n..] {
            topology |= record[9][3] != 0;
            *record = [[0; 4]; 11];
        }
        if full || topology || changes.len() > capacity / 8 {
            changes.clear();
            changes.push(0..capacity);
        }
        stats.resident_bytes += (capacity * CANDIDATE) as u64;
        stats.candidate_bytes += (changes.iter().map(Range::len).sum::<usize>() * CANDIDATE) as u64;
        Ok(Plan {
            cache: self,
            segments,
            changes,
            tolerance: scene.max_error_pixels,
            hierarchical_z: stats.hierarchical_z,
            shadows: stats.shadows,
            mixed,
        })
    }
}
fn same(a: Option<&super::NativeTexture>, b: Option<&super::NativeTexture>) -> bool {
    match (a, b) {
        (Some(x), Some(y)) => std::ptr::eq(x, y),
        (None, None) => true,
        _ => false,
    }
}
fn mark(changes: &mut Vec<Range<usize>>, i: usize) {
    if let Some(last) = changes.last_mut()
        && last.end == i
    {
        last.end += 1;
    } else {
        changes.push(i..i + 1);
    }
}
impl Plan<'_> {
    #[allow(
        clippy::too_many_arguments,
        reason = "pass attachments and draw boundaries have independent lifetimes"
    )]
    pub(super) fn record(
        &self,
        batch: &mut ComputeBatch,
        pass: &mut graphics::Pass,
        f: &Frame<'_>,
        stage: Stage,
        textures: &[ResourceId],
        z: ResourceId,
        boundaries: &[(usize, usize)],
    ) -> Result {
        let device = self
            .cache
            .device
            .as_ref()
            .ok_or("missing candidate store")?;
        let changed = self.cache.accepted.take().is_none_or(|flag| !flag.get());
        let patches = if changed {
            self.changes
                .iter()
                .map(|r| {
                    (
                        r.start * CANDIDATE,
                        bytemuck::cast_slice(&self.cache.prior[r.clone()]),
                    )
                })
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        let input = batch.import_buffer(device, &patches)?;
        self.cache.accepted.set(Some(batch.acceptance()));
        let atlas = f.cascades.as_ref().filter(|_| stage == Stage::Shadow);
        // Compact complete windows. args_offset and the culling kernel
        // must agree on the number of active planes even when the last
        // physical tile is cached. Pass its physical ID separately.
        let planes = atlas.map_or(1, |a| a.redraw.iter().filter(|b| **b).count());
        let capacity = self.cache.prior.len();
        // Plane-major output keeps each constant window aligned. A segment
        // never crosses a window or aliases another projection's arguments.
        let mut direct = std::mem::take(&mut pass.draws).into_iter();
        let mut cuts = boundaries.iter().peekable();
        let total = direct.len();
        pass.draws.reserve(total + self.segments.len() * planes);
        for plane in 0..planes {
            let base = (plane * capacity) as u32;
            for s in &self.segments {
                if plane == 0 && !direct.as_slice().is_empty() {
                    // Only the colour/depth projections need strict ordering.
                    // Shadow pages are already sorted by binding.
                    if stage == Stage::Shadow {
                        pass.draws.extend(direct.by_ref());
                    } else {
                        while cuts.next_if(|(slot, _)| *slot < s.source).is_some() {}
                        let end = cuts.peek().map_or(total, |(_, i)| *i);
                        let begin = total - direct.len();
                        pass.draws.extend(direct.by_ref().take(end - begin));
                    }
                }
                let d = &f.draws[s.source];
                let stream = d.stream.map(|t| batch.import_texture(t)).transpose()?;
                let prior = d
                    .previous
                    .filter(|_| stage == Stage::Warp)
                    .map(|t| batch.import_texture(t))
                    .transpose()?;
                pass.draws.push(graphics::Draw {
                    geometry: f.geometry(s.mesh)?,
                    count: s.mesh.count,
                    texture: textures[d.atlas],
                    stream,
                    prior,
                    constants: [[0.; 4]; 8],
                    meshlets: None,
                    candidates: Some(base + s.span.start..base + s.span.end),
                });
            }
        }
        pass.draws.extend(direct);
        let output = batch.scratch(capacity * OUTPUT * planes)?;
        let [w, h] = f.targets.size;
        let mode = stage.mode();
        let mut uniforms = f.camera.to_cols_array_2d().to_vec();
        uniforms.extend(f.shadow.to_cols_array_2d());
        uniforms.push([w as f32, h as f32, self.tolerance, mode]);
        uniforms.push([
            f32::from(u8::from(stage == Stage::Shadow)),
            if self.shadows {
                f.shadow_tile as f32
            } else {
                0.
            },
            if atlas.is_some() { planes as f32 } else { 0. },
            stage.auxiliary(self.hierarchical_z),
        ]);
        if let Some(map) = atlas {
            for (index, (clip, packed)) in map.clip.iter().zip(&map.atlas).enumerate() {
                if !map.redraw[index] {
                    continue;
                }
                uniforms.extend(clip.to_cols_array_2d());
                uniforms.extend(packed.to_cols_array_2d());
                uniforms.push([(index + 1) as f32, 0., 0., 0.]);
            }
        }
        let config = batch.buffer(bytemuck::cast_slice(&uniforms).to_vec())?;
        let hierarchy = self.hierarchical_z && matches!(stage, Stage::Color | Stage::Opaque);
        let mut ids = vec![input, output, config];
        if hierarchy {
            let bytes = pipeline::hierarchy_bytes([w, h]);
            ids.extend([z, batch.scratch(bytes)?]);
        }
        let graph = pipeline::build(
            (capacity / WINDOW) as u32,
            hierarchy,
            [w, h],
            false,
            false,
            planes as u32,
        )?;
        record_bindings(batch, &graph, &ids)?;
        pass.indirect = Some(output);
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(any(feature = "dx12", feature = "vulkan"))]
    #[test]
    fn visibility_rejects_only_fully_covered_candidates_on_device() -> Result {
        let ctx = crate::scene3d::lifetime_tests::context()?;
        let graph = pipeline::build(1, true, [64, 64], false, false, 1)?;
        let mut data = vec![[[0u32; 4]; 11]; WINDOW];
        let matrix = glam::Mat4::IDENTITY.to_cols_array_2d();
        data[0][..4].copy_from_slice(&matrix.map(|c| c.map(f32::to_bits)));
        data[0][9][3] = 3;
        let mut config = matrix.to_vec();
        config.extend(matrix);
        config.extend([[64., 64., 0., 0.], [0.; 4]]);
        for (radius, hole, expected) in [
            (0.01f32, false, 0),
            (0.2, false, 0),
            (0.01, true, 1),
            (0.2, true, 1),
        ] {
            let mut z = vec![0u8; 64 * 64 * 4];
            for p in z.as_chunks_mut::<4>().0 {
                p[3] = 255;
            }
            if hole {
                z[4 * (32 * 64 + 32) + 3] = 0;
            }
            data[0][8] = [
                (-radius).to_bits(),
                (-radius).to_bits(),
                0.7f32.to_bits(),
                0,
            ];
            data[0][9][..3].copy_from_slice(&[radius, radius, 0.8].map(f32::to_bits));
            let mut batch = ComputeBatch::new();
            let input = batch.buffer(bytemuck::cast_slice(&data).to_vec())?;
            let visible = batch.scratch(WINDOW * OUTPUT)?;
            let args = batch.buffer(bytemuck::cast_slice(&config).to_vec())?;
            let depth = batch.texture_rgba8([64, 64], z)?;
            let hierarchy = batch.scratch(16 * 17 * 4)?;
            record_bindings(
                &mut batch,
                &graph,
                &[input, visible, args, depth, hierarchy],
            )?;
            batch.readback(visible)?;
            let output = ctx.submit_compute(&batch)?.readback()?;
            let at = WINDOW * INSTANCE_BYTES + 4;
            assert_eq!(
                u32::from_le_bytes(output[0][at..at + 4].try_into()?),
                expected
            );
        }
        ctx.check_validation()?;
        Ok(())
    }
    #[test]
    fn visibility_respects_padded_storage_and_dispatch_limits() {
        let bytes = (9 * WINDOW * CANDIDATE) as u32;
        assert!(!enabled(0, bytes, 9, 1));
        assert!(!enabled(1025, bytes, 9, 2));
        assert!(!enabled(1, bytes, 9, 10));
        assert_eq!(
            enabled(1, bytes, 9, 2),
            cfg!(any(feature = "dx12", feature = "vulkan"))
        );
        assert!(!enabled(1025, bytes - 1, 9, 1));
        assert!(!enabled(1025, bytes, 8, 1));
        assert_eq!(
            enabled(1025, bytes, 9, 1),
            cfg!(any(feature = "dx12", feature = "vulkan"))
        );
        assert!(!enabled(usize::MAX, u32::MAX, u32::MAX, 1));
    }

    #[test]
    fn visibility_reserves_arguments_without_uploading_zeros() -> Result<()> {
        let mut batch = ComputeBatch::new();
        let id = batch.scratch(128 * (128 + 20))?;
        assert_eq!(batch.size(id)?, 128 * (128 + 20));
        assert!(batch.resources()[id.index()].bytes().is_empty());
        assert!(batch.scratch(0).is_err());
        assert!(batch.scratch(3).is_err());
        Ok(())
    }
}
