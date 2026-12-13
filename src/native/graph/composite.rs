//! Keep the UI attachment independent from the changing background. The
//! final composite always executes, including when the retained UI is idle.
use super::{NativeContext, NativeError, NativeSubmission, NativeTexture};
use crate::{
    NativeShaderBatch, ShaderBinding, ShaderBindingKind as B, ShaderDispatch, ShaderKernel,
    ShaderPass, ShaderPipeline, ShaderResource, ShaderResourceKind, ShaderSources,
    ShaderTextureFormat,
};

pub(super) fn pipeline([w, h]: [u32; 2]) -> Result<ShaderPipeline, Box<dyn std::error::Error>> {
    let format = ShaderTextureFormat::Rgba8Unorm;
    let kernel = ShaderKernel::new(
        ShaderSources {
            hlsl: Some(include_str!("../../shaders/source_over.hlsl").into()),
            metal: Some(include_str!("../../shaders/source_over.metal").into()),
        },
        "source_over",
        [8, 8, 1],
        [
            ("base", B::Texture),
            ("ui", B::Texture),
            ("result", B::WriteTexture(format)),
        ]
        .into_iter()
        .enumerate()
        .map(|(i, (name, kind))| ShaderBinding {
            name: name.into(),
            slot: i as u32,
            kind,
        })
        .collect(),
    )?;
    let resources = (0..3)
        .map(|index| ShaderResource::External {
            index,
            kind: ShaderResourceKind::Texture(format),
        })
        .collect();
    Ok(ShaderPipeline::new(
        resources,
        vec![ShaderPass {
            kernel,
            bindings: vec![(0, 0), (1, 1), (2, 2)],
            dispatch: ShaderDispatch::Groups([w.div_ceil(8), h.div_ceil(8), 1]),
        }],
    )?)
}
pub(super) fn submit(
    context: &NativeContext,
    pipeline: &ShaderPipeline,
    base: &NativeTexture,
    ui: &NativeTexture,
    result: &NativeTexture,
) -> Result<NativeSubmission, NativeError> {
    let mut batch = NativeShaderBatch::new(context);
    let inputs = [
        batch.import_texture(base)?,
        batch.import_texture(ui)?,
        batch.import_texture(result)?,
    ];
    batch.record(pipeline, &inputs)?;
    batch.submit()
}
