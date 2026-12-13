//! A host-like, asynchronous compute producer independent of the mesh pipeline.
use std::error::Error;
use tileink::{
    NativeContext, NativeShaderBatch, NativeSubmission, NativeTexture, ShaderBinding,
    ShaderBindingKind, ShaderDispatch, ShaderKernel, ShaderPass, ShaderPipeline, ShaderResource,
    ShaderResourceKind, ShaderSources, ShaderTextureFormat,
};

pub fn pipeline(width: u32, height: u32) -> Result<ShaderPipeline, Box<dyn Error>> {
    let format = ShaderTextureFormat::Rgba8Unorm;
    let kernel = ShaderKernel::new(
        ShaderSources {
            hlsl: Some(include_str!("../shaders/producer.hlsl").into()),
            metal: Some(include_str!("../shaders/producer.metal").into()),
        },
        "paint_frame",
        [8, 8, 1],
        vec![
            ShaderBinding {
                name: "frame".into(),
                slot: 0,
                kind: ShaderBindingKind::Uniform(16),
            },
            ShaderBinding {
                name: "pixels".into(),
                slot: 1,
                kind: ShaderBindingKind::WriteTexture(format),
            },
        ],
    )?;
    Ok(ShaderPipeline::new(
        vec![
            ShaderResource::External {
                index: 0,
                kind: ShaderResourceKind::Buffer,
            },
            ShaderResource::External {
                index: 1,
                kind: ShaderResourceKind::Texture(format),
            },
        ],
        vec![ShaderPass {
            kernel,
            bindings: vec![(0, 0), (1, 1)],
            dispatch: ShaderDispatch::Groups([width.div_ceil(8), height.div_ceil(8), 1]),
        }],
    )?)
}

pub fn paint(
    context: &NativeContext,
    pipe: &ShaderPipeline,
    texture: &NativeTexture,
    frame: u32,
) -> Result<NativeSubmission, Box<dyn Error>> {
    let (w, h) = texture.size();
    let mut batch = NativeShaderBatch::new(context);
    let params = batch.buffer(bytemuck::bytes_of(&[w, h, frame, 0]).to_vec())?;
    let target = batch.import_texture(texture)?;
    batch.record(pipe, &[params, target])?;
    Ok(batch.submit()?)
}
