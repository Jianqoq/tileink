//! Verify that the public fragments compose in a consumer-owned kernel.
#[path = "support/graphics.rs"]
mod graphics;
use tileink::{
    NativeShaderBatch, ShaderBinding, ShaderBindingKind as B, ShaderDispatch, ShaderKernel,
    ShaderPass, ShaderPipeline, ShaderResource, ShaderResourceKind as R, ShaderSources,
    ShaderTextureFormat as F,
    scene3d::sampling::{Sequence, distribution::*, shader},
};

const TEST: &str = "
float4 verify_samples(TI_TABLE data,uint k){
    float4 expected=ti_entry(data,42u+8u*k);
    float4 more=ti_entry(data,46u+8u*k);
    float2 uv=float2(ti_unit(ti_pcg(k)),ti_unit(ti_pcg(k+256u)));
    float2 c=ti_cdf(data,0u,4u,uv.x);
    float2 a=ti_alias(data,4u,4u,uv);
    float3 g=ti_grid(data,20u,uint2(2u,2u),uv);
    float3 s=ti_slice(data,26u,2u,ti_pcg(k));
    bool tables=all(abs(float4(c.x,a.x,g.x,g.y)-expected)<0.0001f)
        && all(abs(float4(c.y,a.y,g.z,s.z)-more)<0.0001f);
    float4 d=ti_direction(uv,2u);
    bool pdf=abs(dot(d.xyz,d.xyz)-1.0f)<0.0001f
        && abs(ti_disk(uv).z-0.318309886f)<0.00001f
        && abs(ti_mis(float2(1.0f,2.0f),uint2(2u,1u),true)-0.5f)<0.0001f
        && ti_mis(float2(1e-18f,1e18f),uint2(1u,0u),true)==1.0f
    && abs(ti_primary_footprint(1.0f,0.5f)-25.132741f)<0.00001f && ti_primary_footprint(1.0f,0.0f)==0.0f
        && ti_roulette(0.5f,uv.x)==(uv.x<0.5f?2.0f:0.0f)
        && ti_solid_angle(0.5f,2.0f,0.5f)==2.0f;
    TiReservoir r=ti_offer(ti_empty(),k,1.0f,0.5f,uv.x);
    r=ti_offer(r,k+1u,3.0f,0.5f,uv.y);
    TiReservoir t=ti_merge(ti_empty(),r,2.0f,1u,0.25f);
    float lc=ti_log_mass(1.0f,2.0f,1.0f);
    float ld=ti_log_mass(3.0f,2.0f,2.0f);
    float total=ti_add_mass(ti_add_mass(lc,ld),ti_log_mass(3.0f,0.0f,1.0f));
    float2 split=ti_partition(lc,ti_log_mass(4.0f,2.0f,2.0f),0.75f,0.2f);
    TiReservoir gr=ti_gris_offer(ti_empty(),k,2.0f,3.0f,0.5f,1.0f,uv.x);
    gr=ti_gris_offer(gr,k+1u,2.0f,3.0f,2.0f,0.25f,uv.y);
    bool ris=abs(ti_gris_weight(gr)-3.0f)<0.0001f&&abs(ti_balance(ld,total)-6.0f/7.0f)<0.0001f
        &&abs(split.y-0.6f*8.0f/9.0f)<0.0001f&&t.handle==(uv.y<0.75f?k+1u:k)&&t.count==1u
        && abs(ti_normalization(t)-ti_normalization(r))<0.0001f;
    float4 surface=float4(0.0f,0.0f,1.0f,1.0f);
    float4 obs=ti_history(float3(5.0f,1.0f,1.0f),float2(1.0f,0.0f),true);
    bool history=ti_compatible(surface,surface,uint2(k,k),float2(0.1f,0.9f))
        && all(ti_previous(uint2(1u,1u),uint2(4u,4u),float2(-1.1f,0.0f))==int2(0,1))
        && obs.x==2.0f && obs.y==3.0f && obs.w==4.0f;
    return float4(float(tables),float(pdf),float(ris),float(history));
}
";
const HLSL: &str = r#"
ByteAddressBuffer input_data:register(t0);
#ifdef __spirv__
[[vk::image_format("rgba8")]]
#endif
RWTexture2D<float4> destination:register(u1);
[numthreads(8,8,1)]
void verify(uint2 p:SV_DispatchThreadID){
    destination[p]=verify_samples(input_data,p.x+16u*p.y);
}"#;
const METAL: &str = "
kernel void verify(device const float* input_data [[buffer(0)]],
texture2d<float,access::write> destination [[texture(1)]],uint2 p [[thread_position_in_grid]]){
    destination.write(verify_samples(input_data,p.x+16u*p.y),p);
}";

fn reference() -> Result<Vec<f32>, Box<dyn std::error::Error>> {
    let weights = [1., 0., 1., 2.];
    let c = Cdf::new(&weights)?;
    let a = AliasTable::new(&weights)?;
    let g = Grid::new([2, 2], &weights)?;
    let s = Slices::new([2, 2], &weights, 2)?;
    let mut data = c.data().to_vec();
    data.extend_from_slice(a.data().as_flattened());
    data.extend_from_slice(g.data());
    data.extend_from_slice(s.data().as_flattened());
    assert_eq!(data.len(), 42);
    let hash = |k: u32| {
        let state = k.wrapping_mul(747_796_405).wrapping_add(2_891_336_453);
        let word = (state ^ (state >> (4 + (state >> 28)))).wrapping_mul(277_803_737);
        word ^ (word >> 22)
    };
    for k in 0..256 {
        let uv = [k, k + 256].map(|i| (hash(i) >> 8) as f32 / 16_777_216.);
        let x = c.sample(uv[0]).ok_or("reference draw out of range")?;
        let y = a.sample(uv).ok_or("reference draw out of range")?;
        let z = g.sample(uv).ok_or("reference draw out of range")?;
        data.extend([
            x.value as f32,
            y.value as f32,
            z.value[0] as f32,
            z.value[1] as f32,
            x.probability.value(),
            y.probability.value(),
            z.probability.value(),
            s.sample(hash(k)).probability.value(),
        ]);
    }
    Ok(data)
}
#[test]
fn native_distribution_and_reuse_match_reference() -> Result<(), Box<dyn std::error::Error>> {
    let ctx = graphics::context()?;
    let lib = [
        &Sequence::Pcg.shader_library(),
        shader::DISTRIBUTIONS,
        shader::IMPORTANCE,
        shader::REUSE,
        shader::GRIS,
        shader::HISTORY,
        TEST,
    ]
    .join("\n");
    let kernel = ShaderKernel::new(
        ShaderSources {
            hlsl: Some(format!("{lib}\n{HLSL}")),
            metal: Some(format!(
                "#include <metal_stdlib>\nusing namespace metal;\n{lib}\n{METAL}"
            )),
        },
        "verify",
        [8, 8, 1],
        vec![
            ShaderBinding {
                name: "input_data".into(),
                slot: 0,
                kind: B::ReadBuffer,
            },
            ShaderBinding {
                name: "destination".into(),
                slot: 1,
                kind: B::WriteTexture(F::Rgba8Unorm),
            },
        ],
    )?;
    let program = ShaderPipeline::new(
        vec![
            ShaderResource::External {
                index: 0,
                kind: R::Buffer,
            },
            ShaderResource::External {
                index: 1,
                kind: R::Texture(F::Rgba8Unorm),
            },
        ],
        vec![ShaderPass {
            kernel,
            bindings: vec![(0, 0), (1, 1)],
            dispatch: ShaderDispatch::Groups([2, 2, 1]),
        }],
    )?;
    let mut batch = NativeShaderBatch::new(&ctx);
    let data = batch.buffer(bytemuck::cast_slice(&reference()?).to_vec())?;
    let image = ctx.create_texture(16, 16)?;
    let output = batch.import_texture(&image)?;
    batch.record(&program, &[data, output])?;
    batch.submit()?.wait()?;
    for (i, p) in image.readback()?.readback()?.pixels.into_iter().enumerate() {
        assert_eq!(
            p,
            u32::MAX,
            "lane {i}: table, pdf, RIS, history (LSB first)"
        );
    }
    ctx.check_validation()?;
    Ok(())
}
