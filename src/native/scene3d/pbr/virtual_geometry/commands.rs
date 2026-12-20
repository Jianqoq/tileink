//! A page shares one vertex binding and instance record. The shader writes
//! indexed arguments in source order so coplanar depth ties remain stable.
use super::super::indirect::pipeline;
use super::{Cluster, Demand, Mat4, Page, graphics};
use crate::native::runtime::{
    compute::{ComputeBatch, ResourceId},
    program_shader::pipeline::record_bindings,
};
use std::rc::Rc;

// Two adjacent meshlets from the same refinement always produce at most
// one contiguous draw. Each still gets its own frustum and occlusion test.
// Two 16-bit counts are ample for the 256-triangle meshlet limit.
fn pair(slice: &[Cluster], group: u32, probe: u32) -> [[u32; 4]; 4] {
    let first = &slice[0];
    let mut bounds = [[0; 4]; 4];
    for (c, rows) in slice.iter().zip(bounds.as_chunks_mut::<2>().0) {
        for (dst, src) in rows.iter_mut().zip(c.bounds.extents()) {
            dst[..3].copy_from_slice(&src.map(f32::to_bits));
        }
    }
    let second = slice.get(1).map_or(0, |c| {
        debug_assert_eq!(c.first, first.first + first.count);
        c.count
    });
    debug_assert!(first.count <= 768 && second <= 768);
    bounds[0][3] = first.first;
    bounds[1][3] = first.count | (second << 16);
    bounds[2][3] = group;
    bounds[3][3] = probe;
    bounds
}

#[derive(Default)]
pub(in crate::native::scene3d::pbr) struct Commands {
    pairs: Vec<[[u32; 4]; 4]>,
    pages: Vec<[f32; 4]>,
    requests: Vec<(Rc<Demand>, u64)>,
}
impl Commands {
    pub(in crate::native::scene3d::pbr) fn append(
        &mut self,
        pages: &[Page<'_>],
        clip: Mat4,
        texture: ResourceId,
        constants: graphics::InstanceData,
        draws: &mut Vec<graphics::Draw>,
    ) {
        for p in pages {
            let start = self.pairs.len() as u32;
            for span in &p.spans {
                let group = (self.pages.len() / 8) as u32;
                self.pages.extend(clip.to_cols_array_2d());
                for m in [span.refine, p.parent] {
                    if let Some(metric) = m {
                        let [a, b] = metric.bounds.extents();
                        self.pages
                            .extend([[a[0], a[1], a[2], metric.error], [b[0], b[1], b[2], 0.]]);
                    } else {
                        self.pages.extend([[0.; 4]; 2]);
                    }
                }
                let probe = if let Some(signal) = &span.probe {
                    self.requests.push(signal.clone());
                    self.requests.len() as u32
                } else {
                    0
                };
                self.pairs.extend(
                    span.clusters
                        .chunks(2)
                        .map(|chunk| pair(chunk, group, probe)),
                );
            }
            draws.push(graphics::Draw {
                geometry: Rc::clone(&p.geometry),
                count: p.count,
                texture,
                stream: None,
                prior: None,
                constants,
                candidates: None,
                meshlets: Some(start..self.pairs.len() as u32),
            });
        }
    }
    pub(in crate::native::scene3d::pbr) fn record(
        self,
        batch: &mut ComputeBatch,
        pass: &mut graphics::Pass,
        [w, h]: [u32; 2],
        tolerance: f32,
        z: Option<ResourceId>,
        feedback: bool,
    ) -> Result<Option<super::Feedback>, Box<dyn std::error::Error>> {
        if self.pairs.is_empty() {
            return Ok(None);
        }
        let n = u32::try_from(self.pairs.len())?;
        let mut config = vec![[w as f32, h as f32, tolerance, f32::from_bits(n)]];
        config.extend(self.pages);
        let input = batch.buffer(bytemuck::cast_slice(&self.pairs).to_vec())?;
        let output = batch.scratch(n as usize * graphics::INDEXED_ARGS_BYTES)?;
        let uniform = batch.buffer(bytemuck::cast_slice(&config).to_vec())?;
        let mut ids = vec![input, output, uniform];
        if let Some(depth) = z {
            let bytes = pipeline::hierarchy_bytes([w, h]);
            ids.extend([depth, batch.scratch(bytes)?]);
        }
        let requests = if feedback && !self.requests.is_empty() {
            let flags = batch.buffer(vec![0; self.requests.len() * 4])?;
            ids.push(flags);
            Some((flags, self.requests))
        } else {
            None
        };
        let graph = pipeline::build(
            n.div_ceil(graphics::WINDOW as u32),
            z.is_some(),
            [w, h],
            true,
            requests.is_some(),
            1,
        )?;
        record_bindings(batch, &graph, &ids)?;
        pass.meshlet_args = Some(output);
        Ok(if let Some((flags, entries)) = requests {
            Some(super::Feedback::Indexed {
                output: batch.readback(flags)?,
                entries,
            })
        } else {
            None
        })
    }
}

#[test]
fn gpu_pairs_preserve_order_and_independent_visibility() -> Result<(), Box<dyn std::error::Error>> {
    use super::{Bounds, Vertex};
    let ctx = crate::scene3d::lifetime_tests::context()?;
    let cluster = |x, first, count| Cluster {
        bounds: Bounds::from_indexed(
            &[Vertex {
                position: [x, 0., 0.5],
                normal: [0., 0., 1.],
                uv: [0.; 2],
            }],
            &[0],
        ),
        first,
        count,
        finer: None,
    };
    let mut inputs = Vec::new();
    for (a, b) in [(0., 0.), (0., 3.), (-3., 0.), (-3., 3.)] {
        inputs.push(pair(
            &[cluster(a, 9, 3), cluster(b, 12, 6)],
            0,
            inputs.len() as u32 + 1,
        ));
    }
    inputs.push(pair(&[cluster(0., 18, 768)], 0, 5));
    let mut params = vec![[64., 64., 1., f32::from_bits(inputs.len() as u32)]];
    params.extend(Mat4::IDENTITY.to_cols_array_2d());
    params.extend([[0.; 4]; 4]);
    let mut batch = ComputeBatch::new();
    let input = batch.buffer(bytemuck::cast_slice(&inputs).to_vec())?;
    let args = batch.scratch(inputs.len() * graphics::INDEXED_ARGS_BYTES)?;
    let config = batch.buffer(bytemuck::cast_slice(&params).to_vec())?;
    let flags = batch.buffer(vec![0; inputs.len() * 4])?;
    let graph = pipeline::build(1, false, [64; 2], true, true, 1)?;
    record_bindings(&mut batch, &graph, &[input, args, config, flags])?;
    batch.readback(args)?;
    batch.readback(flags)?;
    let result = ctx.submit_compute(&batch)?.readback()?;
    let words = |i: usize| {
        result[i]
            .as_chunks::<4>()
            .0
            .iter()
            .copied()
            .map(u32::from_le_bytes)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        words(0).as_chunks::<5>().0,
        &[
            [9, 1, 9, 0, 0],
            [3, 1, 9, 0, 0],
            [6, 1, 12, 0, 0],
            [0, 1, 9, 0, 0],
            [768, 1, 18, 0, 0]
        ]
    );
    assert_eq!(words(1), [1, 1, 1, 0, 1]);
    ctx.check_validation()?;
    Ok(())
}
