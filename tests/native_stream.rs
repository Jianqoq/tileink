//! Transient storage streams must have the same binding range and lifetime as a copy.
#![cfg(any(feature = "dx12", feature = "vulkan"))]
#[path = "support/graphics.rs"]
mod graphics;

use tileink::{
    NativeShaderBatch, ShaderBinding, ShaderBindingKind as B, ShaderDispatch, ShaderKernel,
    ShaderPass, ShaderPipeline, ShaderResource, ShaderResourceKind as R, ShaderSources,
    ShaderTextureFormat as F,
};

#[test]
fn streaming_reads_respect_range_offset_and_in_flight_ownership()
-> Result<(), Box<dyn std::error::Error>> {
    let ctx = graphics::context()?;
    let source = r#"
cbuffer params:register(b0){uint4 expected;}
ByteAddressBuffer stream_bytes:register(t1);
#ifdef __spirv__
[[vk::image_format("rgba8")]]
#endif
RWTexture2D<float4> result_tex:register(u2);
[numthreads(1,1,1)]
void probe() {
    uint n; stream_bytes.GetDimensions(n);
    bool ok=n==expected.x && stream_bytes.Load(0)==expected.y && stream_bytes.Load(n-4)==expected.z;
    result_tex[uint2(0,0)]=ok ? 1.0f : 0.0f;
}"#;
    let kernel = ShaderKernel::new(
        ShaderSources {
            hlsl: Some(source.into()),
            metal: None,
        },
        "probe",
        [1, 1, 1],
        [
            ("params", B::Uniform(16)),
            ("stream_bytes", B::ReadBuffer),
            ("result_tex", B::WriteTexture(F::Rgba8Unorm)),
        ]
        .into_iter()
        .enumerate()
        .map(|(slot, (name, kind))| ShaderBinding {
            name: name.into(),
            slot: slot as u32,
            kind,
        })
        .collect(),
    )?;
    let program = ShaderPipeline::new(
        [R::Buffer, R::Buffer, R::Texture(F::Rgba8Unorm)]
            .into_iter()
            .enumerate()
            .map(|(index, kind)| ShaderResource::External { index, kind })
            .collect(),
        vec![ShaderPass {
            kernel,
            bindings: vec![(0, 0), (1, 1), (2, 2)],
            dispatch: ShaderDispatch::Groups([1, 1, 1]),
        }],
    )?;
    // Alternate resident and copy sizes. Smaller reused slots must expose
    // the new descriptor range even when the underlying capacity is larger.
    for (round, sizes) in [[65_540, 262_144], [65_536, 65_532], [131_076, 65_540]]
        .into_iter()
        .enumerate()
    {
        let mut frames = Vec::new();
        for n in sizes {
            let first = n as u32 + round as u32;
            let mut data = vec![0; n];
            data[..4].copy_from_slice(&first.to_le_bytes());
            data[n - 4..].copy_from_slice(&(!first).to_le_bytes());
            let mut batch = NativeShaderBatch::new(&ctx);
            let params =
                batch.buffer(bytemuck::cast_slice(&[n as u32, first, !first, 0]).to_vec())?;
            let input = batch.buffer(data)?;
            let image = ctx.create_texture(1, 1)?;
            let output = batch.import_texture(&image)?;
            batch.record(&program, &[params, input, output])?;
            frames.push((batch.submit()?, image));
        }
        for (job, image) in frames {
            job.wait()?;
            assert_eq!(image.readback()?.readback()?.pixels, [u32::MAX]);
        }
    }
    ctx.check_validation()?;
    Ok(())
}
