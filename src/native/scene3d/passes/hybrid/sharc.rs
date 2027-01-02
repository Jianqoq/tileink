//! Seed tracing and history resolve for SHaRC-backed indirect lighting.
use super::bindings::Frame;
use crate::scene3d::{
    hybrid::{
        OrcaSharc,
        orca_sharc::{Cache, Frame as CacheFrame},
        program::Pass,
        restir_gi::Source,
    },
    passes::Result,
    sampling::SamplingDevice,
};
use crate::{NativeShaderBatch, NativeShaderResource as Res, NativeTexture};

#[derive(Clone, Copy)]
pub(in crate::native::scene3d) struct Request<'a> {
    pub settings: OrcaSharc,
    pub source: &'a Source,
    pub eye: [f32; 4],
    pub history: bool,
}

pub(in crate::native::scene3d) struct Seeds<'a> {
    cache: CacheFrame<'a>,
    rays: Res,
}

pub(in crate::native::scene3d) struct Updated<'a>(Seeds<'a>);
pub(in crate::native::scene3d) struct Resolved<'a> {
    seeds: Seeds<'a>,
    moved: bool,
}

impl Updated<'_> {
    pub const fn bindings(&self) -> [Res; 3] {
        [self.0.cache.table, self.0.cache.options, self.0.rays]
    }

    pub const fn signal(&self) -> &NativeTexture {
        self.0.cache.signal
    }
}

pub(in crate::native::scene3d) fn clear<'a>(
    batch: &mut NativeShaderBatch,
    device: &SamplingDevice,
    size: [u32; 2],
    cache: &'a mut Cache,
    request: Request<'_>,
) -> Result<CacheFrame<'a>> {
    cache.begin_frame(
        batch,
        device,
        size,
        request.settings,
        request.source,
        request.eye,
        request.history,
    )
}

pub(in crate::native::scene3d) fn trace_seeds<'a>(
    batch: &mut NativeShaderBatch,
    frame: &mut Frame<'_>,
    [receivers, geometry]: [Res; 2],
    cache: CacheFrame<'a>,
) -> Result<Seeds<'a>> {
    let rays = frame.run(
        batch,
        Pass::SharcSeeds,
        &[receivers, geometry, cache.table, cache.options],
        cache.seeds,
    )?;
    Ok(Seeds { cache, rays })
}

pub(in crate::native::scene3d) fn update<'a>(
    batch: &mut NativeShaderBatch,
    seeds: Seeds<'a>,
) -> Result<Resolved<'a>> {
    let moved = seeds.cache.resolve(batch)?;
    Ok(Resolved { seeds, moved })
}

pub(in crate::native::scene3d) fn publish<'a>(
    batch: &mut NativeShaderBatch,
    resolved: Resolved<'a>,
) -> Result<Updated<'a>> {
    if resolved.moved {
        resolved.seeds.cache.publish(batch)?;
    }
    Ok(Updated(resolved.seeds))
}
