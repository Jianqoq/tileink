//! Map scene-linear radiance to the native display target once, after filtering.
use super::{NativeContext, NativeSubmission, NativeTexture, Result, invalid};
use crate::{
    NativeShaderBatch, ShaderBinding, ShaderBindingKind as B, ShaderDispatch, ShaderKernel,
    ShaderPass, ShaderPipeline, ShaderResource, ShaderResourceKind as R, ShaderSources,
    ShaderTextureFormat as F,
};
use std::time::Instant;
pub(super) fn submit(
    encode: &ShaderPipeline,
    ctx: &NativeContext,
    color: &NativeTexture,
    exposure: f32,
    target: &NativeTexture,
    jobs: &mut Vec<NativeSubmission>,
) -> Result<()> {
    let start = Instant::now();
    let mut b = NativeShaderBatch::new(ctx);
    let args = [
        b.buffer(bytemuck::bytes_of(&[exposure, 0., 0., 0.]).to_vec())?,
        b.import_texture(color)?,
        b.overwrite_texture(target)?,
    ];
    b.record(encode, &args)?;
    jobs.push(b.submit()?.measured("Ray display", start, 0));
    Ok(())
}
pub(super) fn pipeline([w, h]: [u32; 2]) -> Result<ShaderPipeline> {
    let source = include_str!("../../../../shaders/sampling/scene/ray_output.hlsl").to_owned();
    let names = ["Params", "source", "display"];
    let mut resources = vec![];
    let mut bindings = vec![];
    for (i, name) in names.iter().enumerate() {
        let (kind, usage) = if i == 0 {
            (B::Uniform(16), R::Buffer)
        } else if i == 1 {
            (B::Texture, R::Texture(F::Rgba32Float))
        } else {
            (B::WriteTexture(F::Rgba8Unorm), R::Texture(F::Rgba8Unorm))
        };
        resources.push(ShaderResource::External {
            index: i,
            kind: usage,
        });
        bindings.push(ShaderBinding {
            slot: i as u32,
            name: (*name).into(),
            kind,
        });
    }
    let kernel = ShaderKernel::new(
        ShaderSources {
            hlsl: Some(source),
            metal: None,
        },
        "main",
        [8, 8, 1],
        bindings,
    )
    .map_err(|e| invalid(&e.to_string()))?;
    ShaderPipeline::new(
        resources,
        vec![ShaderPass {
            kernel,
            bindings: (0..names.len()).map(|i| (i as u32, i)).collect(),
            dispatch: ShaderDispatch::Groups([w.div_ceil(8), h.div_ceil(8), 1]),
        }],
    )
    .map_err(|e| invalid(&e.to_string()))
}
