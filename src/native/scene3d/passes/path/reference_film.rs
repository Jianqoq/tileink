//! Progressive reference accumulation, comparison and error reduction.
use crate::scene3d::passes::dispatch;
use crate::scene3d::passes::{Result, display as output, invalid};
use crate::{
    NativeShaderBatch, NativeTexture, ShaderBindingKind as B, ShaderPipeline, ShaderResource,
    ShaderResourceKind as R, ShaderTextureFormat as F,
};

pub(in crate::native::scene3d) fn accumulate(
    batch: &mut NativeShaderBatch,
    shader: &ShaderPipeline,
    films: &[NativeTexture; 2],
    path: &NativeTexture,
    last: usize,
    index: u32,
) -> Result<()> {
    // The first sample has no previous accumulation.
    let previous = if index == 0 { path } else { &films[last] };
    let args = [
        batch.buffer(bytemuck::bytes_of(&[index + 1, 0, 0, 0]).to_vec())?,
        batch.import_texture(previous)?,
        batch.import_texture(path)?,
        batch.overwrite_texture(&films[1 - last])?,
    ];
    dispatch(batch, shader, &args)
}

pub(in crate::native::scene3d) fn preview(
    batch: &mut NativeShaderBatch,
    shader: &ShaderPipeline,
    display: &output::Display,
    [raw, target, mean]: [&NativeTexture; 3],
    exposure: f32,
    params: [u32; 8],
) -> Result<()> {
    let source = batch.import_texture(raw)?;
    let args = [
        display.input(batch, raw, source, exposure, None)?,
        source,
        batch.overwrite_texture(target)?,
        batch.import_texture(mean)?,
        batch.buffer(bytemuck::bytes_of(&params).to_vec())?,
    ];
    dispatch(batch, shader, &args)
}

pub(in crate::native::scene3d) fn reduce(
    batch: &mut NativeShaderBatch,
    shader: &ShaderPipeline,
    mean: &NativeTexture,
    tiles: &NativeTexture,
) -> Result<()> {
    let args = [batch.import_texture(mean)?, batch.overwrite_texture(tiles)?];
    dispatch(batch, shader, &args)
}

pub(in crate::native::scene3d) fn pipeline(
    [w, h]: [u32; 2],
    reduce: bool,
) -> Result<ShaderPipeline> {
    let shader = include_str!("../../../../shaders/sampling/scene/reference_mean.hlsl");
    let mut kinds = Vec::new();
    let (source, side, bindings) = if reduce {
        (
            format!("#define REDUCE_ERROR 1\n{shader}"),
            16u32,
            vec![
                ("film", B::Texture, 0),
                ("blocks", B::WriteTexture(F::Rgba32Float), 1),
            ],
        )
    } else {
        kinds.push(R::Buffer);
        (
            shader.into(),
            8,
            vec![
                ("Count", B::Uniform(16), 0),
                ("previousFilm", B::Texture, 1),
                ("path", B::Texture, 2),
                ("updated", B::WriteTexture(F::Rgba32Float), 3),
            ],
        )
    };
    kinds.resize(bindings.len(), R::Texture(F::Rgba32Float));
    let pass = output::pass(
        source,
        [side, side, 1],
        [w.div_ceil(side), h.div_ceil(side), 1],
        &bindings,
    )?;
    let resources = kinds
        .into_iter()
        .enumerate()
        .map(|(index, kind)| ShaderResource::External { index, kind })
        .collect();
    ShaderPipeline::new(resources, vec![pass]).map_err(|e| invalid(&e.to_string()))
}
