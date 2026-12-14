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
pub(in crate::native::scene3d::pbr) type Counts = Rc<Cell<(u64, [u32; 64])>>;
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
        data.push([w as f32, h as f32, map.local_faces.start as f32, 0.]);
        data.push(f.table[0][33]);
        data.push(f.table[0][34]);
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
        let hits = batch.buffer(vec![0; 256])?;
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
    let counts = Rc::new(Cell::new((0, [0; 64])));
    let apply = |tick, bytes: Vec<u8>| {
        Feedback::Shadow {
            output: 0,
            tick,
            counts: Rc::clone(&counts),
        }
        .apply(&[bytes]);
    };
    let mut words = [0u32; 64];
    words[63] = 351;
    apply(10, bytemuck::cast_slice(&words).to_vec());
    apply(9, vec![0; 256]);
    apply(11, vec![1; 250]);
    assert_eq!(counts.get(), (10, words));
}
