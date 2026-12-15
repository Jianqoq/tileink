//! Estimate fine-page demand from actual visible receivers, independently
//! of caster visibility. The next completed sample only changes priorities.
//! Every split retains its full parent, even with missing or late feedback.
use super::super::virtual_geometry::Feedback;
use super::super::{Frame, NativeError, NativeSubmission};
use crate::{
    ShaderBinding, ShaderBindingKind as B, ShaderDispatch, ShaderKernel, ShaderPass,
    ShaderPipeline, ShaderResource, ShaderResourceKind as R, ShaderSources, ShaderTextureFormat,
    native::runtime::{compute::ComputeBatch, program_shader::pipeline::record_bindings},
};
use std::{cell::Cell, rc::Rc};
pub(in crate::native::scene3d::pbr) type Counts = Rc<Cell<(u64, [u32; 256])>>;
// Pages compete by the highest set bit of the receiver count. Camera
// jitter can cross a power of two for a single frame, swapping two pages
// and flashing between coarse and fine PCF. Hold the previous priority
// within a 1/16 band on either side, without delaying arrivals or exits.
pub(in crate::native::scene3d::pbr) fn apply(counts: &Counts, tick: u64, bytes: &[u8]) {
    let (last, mut priorities) = counts.get();
    if tick <= last || bytes.len() != std::mem::size_of_val(&priorities) {
        return;
    }
    for (previous, word) in priorities.iter_mut().zip(bytes.as_chunks::<4>().0) {
        let hits = u32::from_le_bytes(*word);
        if *previous > 0 && hits > 0 && previous.ilog2().abs_diff(hits.ilog2()) == 1 {
            let boundary = 1 << hits.max(*previous).ilog2();
            if boundary >= 16 && hits.abs_diff(boundary) <= boundary / 16 {
                continue;
            }
        }
        *previous = hits;
    }
    counts.set((tick, priorities));
}

pub(in crate::native::scene3d::pbr) fn record(
    f: &Frame<'_>,
    tick: u64,
) -> Result<NativeSubmission, NativeError> {
    let start = std::time::Instant::now();
    let render = || -> Result<_, Box<dyn std::error::Error>> {
        let mut batch = ComputeBatch::new();
        let [w, h] = f.targets.size;
        let map = f.cascades.as_ref().ok_or("shadow request without atlas")?;
        let mut data = f.camera.inverse().to_cols_array_2d().to_vec();
        // Project a parent texel onto the screen at the receiver depth.
        // The inverse light row length is the half width in world units.
        let scale = h as f32 * f.camera.row(1).truncate().length() / f.table[0][92][0];
        // Negative scale marks world-space clipmap selection, which
        // ignores view-space split distances for all receivers.
        let scale = if f.table[0][16][3] == 2. {
            -scale
        } else {
            scale
        };
        data.push([w as f32, h as f32, map.local_faces.start as f32, scale]);
        data.push(f.table[0][33]);
        data.push(f.table[0][34]);
        let ocean = f.table[0][95];
        data.push([
            ocean[0],
            3.0 / f.table[0][92][0],
            if f.table[0][102][1].fract() > 0. {
                8.
            } else {
                4.
            },
            ocean[3],
        ]);

        for m in &map.clip[..map.local_faces.start] {
            data.extend(m.to_cols_array_2d());
        }
        let constants = batch.buffer(bytemuck::cast_slice(&data).to_vec())?;
        let z = batch.import_texture(
            f.targets
                .depth
                .as_ref()
                .ok_or("shadow request without depth")?,
        )?;
        let hits = batch.buffer(vec![0; 1024])?;
        let layout = [
            ("config", B::ReadBuffer),
            ("depth_map", B::Texture),
            ("counts", B::ReadWriteBuffer),
        ];
        let kernel = ShaderKernel::new(
            ShaderSources {
                hlsl: Some(include_str!("../../../../shaders/shadow_demand.hlsl").into()),
                metal: None,
            },
            "receivers",
            [8, 8, 1],
            layout
                .into_iter()
                .enumerate()
                .map(|(i, (name, kind))| ShaderBinding {
                    slot: i as u32,
                    name: name.into(),
                    kind,
                })
                .collect(),
        )?;
        let resources = [
            R::Buffer,
            R::Texture(ShaderTextureFormat::Rgba8Unorm),
            R::Buffer,
        ]
        .into_iter()
        .enumerate()
        .map(|(index, kind)| ShaderResource::External { index, kind })
        .collect();
        let graph = ShaderPipeline::new(
            resources,
            vec![ShaderPass {
                kernel,
                bindings: vec![(0, 0), (1, 1), (2, 2)],
                dispatch: ShaderDispatch::Groups([w.div_ceil(32), h.div_ceil(32), 1]),
            }],
        )?;
        record_bindings(&mut batch, &graph, &[constants, z, hits])?;
        let output = batch.readback(hits)?;
        Ok((
            batch,
            Feedback::Shadow {
                output,
                tick,
                counts: Rc::clone(&f.targets.shadow_hits),
            },
        ))
    };
    let (batch, msg) = render().map_err(NativeError::Recording)?;
    Ok(f.ctx
        .submit_compute(&batch)?
        .with_page_feedback(Some(msg))
        .measured("Shadow page demand", start, 0))
}

#[test]
fn old_or_truncated_receipts_cannot_erase_newer_page_requests() {
    let counts = Rc::new(Cell::new((0, [0; 256])));
    let apply = |tick, bytes: Vec<u8>| {
        Feedback::Shadow {
            output: 0,
            tick,
            counts: Rc::clone(&counts),
        }
        .apply(&[bytes]);
    };
    let mut words = [0u32; 256];
    words[63] = 351;
    apply(10, bytemuck::cast_slice(&words).to_vec());
    apply(9, vec![0; 1024]);
    apply(11, vec![1; 250]);
    assert_eq!(counts.get(), (10, words));
}

#[test]
fn jitter_near_a_priority_boundary_does_not_swap_fine_shadow_pages() {
    let counts = Rc::new(Cell::new((0, [0; 256])));
    let mut tick = 0;
    let mut rank = |hits: u32| {
        let mut words = [0u32; 256];
        words[4] = hits;
        tick += 1;
        Feedback::Shadow {
            output: 0,
            tick,
            counts: Rc::clone(&counts),
        }
        .apply(&[bytemuck::cast_slice(&words).to_vec()]);
        counts.get().1[4].leading_zeros()
    };
    let coarse = rank(4091);
    assert_eq!(rank(4117), coarse);
    assert_eq!(rank(4079), coarse);
    let fine = rank(5000);
    assert!(fine < coarse);
    assert_eq!(rank(4080), fine);
    assert_eq!(rank(3000), coarse);
    assert_eq!(rank(0), 32);
    assert_eq!(rank(4096), fine);
    assert_eq!(rank(u32::MAX), 0);
    assert_eq!(rank(1), 31);
}
