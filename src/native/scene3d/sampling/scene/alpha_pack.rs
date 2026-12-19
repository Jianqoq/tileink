//! One-time GPU conversion of immutable coverage and base color textures.
use super::{Result, invalid};
use crate::{
    NativeShaderBatch, NativeTexture, ShaderBinding, ShaderBindingKind as B, ShaderDispatch,
    ShaderKernel, ShaderPass, ShaderPipeline, ShaderResource, ShaderResourceKind as R,
    ShaderSources, ShaderTextureFormat as F,
};

pub(super) fn build(source: &NativeTexture, rect: [u32; 4]) -> Result<NativeTexture> {
    let [_, _, w, h] = rect;
    let taps = source.context.create_texture(w, h)?;
    let mut b = NativeShaderBatch::new(&source.context);
    let args = [
        b.buffer(bytemuck::bytes_of(&rect).to_vec())?,
        b.import_texture(source)?,
        b.overwrite_texture(&taps)?,
    ];
    let shader = include_str!("../../../../shaders/sampling/scene/alpha_pack.hlsl");
    b.record(
        &pipeline([w, h], shader.to_owned(), F::Rgba8Unorm, 16)?,
        &args,
    )?;
    let _job = b.submit()?;
    Ok(taps)
}

pub(super) fn pipeline(
    [w, h]: [u32; 2],
    source: String,
    format: F,
    uniform: u32,
) -> Result<ShaderPipeline> {
    let names = ["Params", "source", "taps"];
    let mut resources = vec![];
    let mut bindings = vec![];
    for (i, name) in names.iter().enumerate() {
        let (kind, usage) = if i == 0 {
            (B::Uniform(uniform), R::Buffer)
        } else if i == 1 {
            (B::Texture, R::Texture(F::Rgba8Unorm))
        } else {
            (B::WriteTexture(format), R::Texture(format))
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
