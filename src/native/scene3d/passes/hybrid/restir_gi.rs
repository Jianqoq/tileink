//! `ReSTIR` GI candidate generation and resolve.
use super::bindings::Frame;
use crate::scene3d::{
    hybrid::{
        RestirGi,
        program::Pass,
        restir_gi::{History, Source},
    },
    passes::Result,
    sampling::SamplingDevice,
};
use crate::{NativeShaderBatch, NativeShaderResource as Res, NativeTexture};

#[derive(Clone, Copy)]
pub(in crate::native::scene3d) struct Request<'a> {
    pub settings: RestirGi,
    pub continuation: f32,
    pub frame: u32,
    pub history: bool,
    pub source: &'a Source,
}

pub(in crate::native::scene3d) struct Bindings {
    inputs: [Res; 6],
    pub signal: NativeTexture,
}

pub(in crate::native::scene3d) fn bind(
    batch: &mut NativeShaderBatch,
    device: &SamplingDevice,
    size: [u32; 2],
    history: &mut Option<History>,
    [receivers, geometry, old_geometry]: [Res; 3],
    request: Request<'_>,
) -> Result<Bindings> {
    let fields = History::acquire(history, device, size)?;
    let (positions, records, options) = fields.bind(
        batch,
        request.settings,
        request.continuation,
        request.frame,
        request.history,
        request.source,
    )?;
    Ok(Bindings {
        inputs: [
            receivers,
            geometry,
            old_geometry,
            positions,
            records,
            options,
        ],
        signal: fields.signal.clone(),
    })
}

pub(in crate::native::scene3d) fn candidates(
    batch: &mut NativeShaderBatch,
    frame: &mut Frame<'_>,
    bindings: &Bindings,
) -> Result<()> {
    frame.record_lit_geometry(batch, Pass::RestirGiCandidate, &bindings.inputs)
}

pub(in crate::native::scene3d) fn resample(
    batch: &mut NativeShaderBatch,
    frame: &mut Frame<'_>,
    bindings: &Bindings,
) -> Result<Res> {
    frame.run(
        batch,
        Pass::RestirGiResolve,
        &bindings.inputs,
        &bindings.signal,
    )
}

pub(in crate::native::scene3d) fn trace(
    batch: &mut NativeShaderBatch,
    frame: &mut Frame<'_>,
    bindings: &Bindings,
) -> Result<Res> {
    frame.run(batch, Pass::RestirGi, &bindings.inputs, &bindings.signal)
}
