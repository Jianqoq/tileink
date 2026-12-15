//! Exercise the actual shader at a four-page junction and across a steep blocker.
use crate::{
    NativeShaderBatch, ShaderBinding, ShaderBindingKind as B, ShaderDispatch, ShaderKernel,
    ShaderPass, ShaderPipeline, ShaderResource, ShaderResourceKind as R, ShaderSources,
    ShaderTextureFormat as F,
};

#[test]
fn page_corner_and_steep_shadow_crossing() -> Result<(), Box<dyn std::error::Error>> {
    let ctx = crate::scene3d::lifetime_tests::context()?;
    let hlsl = concat!(
        r#"
#define DIRECTORY_PARAM int unused
#define PAGE_ARG unused
#define PAGE_AT(y,x) (((x)==0&&(y)==0)?0.0f:1.0f)
"#,
        include_str!("../../../../shaders/page_blend.hlsli"),
        r#"
#define SMRT_IMAGE int
float shadow_depth(int unused,int2 origin,int side,int2 p){
    return p.x==0?0.0f:0.9f;
}
"#,
        include_str!("../../../../shaders/smrt.hlsli"),
        r#"
#ifdef __spirv__
[[vk::image_format("rgba8")]]
#endif
RWTexture2D<float4> result : register(u0);
[numthreads(1,1,1)]
void check_shadow(uint3 id : SV_DispatchThreadID){
    float a=page_blend(0,1,int2(0,1),float2(64,0),64.0f,1.0f,0);
    float b=page_blend(0,1,int2(1,1),float2(0,0),64.0f,1.0f,0);
    float c=page_blend(0,1,int2(1,1),float2(32,32),64.0f,1.0f,0);
    float d=trace_sun(0,int2(0,0),4,float2(0,0),1.0f,float2(0,0),0.5f,sqrt(2.0f),1).x;
    // At each side of a smooth convex silhouette the plane slopes
    // approach infinity with opposite signs. A flat wall must still use
    // its exact slope, including at a nearly grazing angle.
    float flat=receiver_gradient(0.001f,0.0f);
    float negative=receiver_gradient(-0.001f,0.04f);
    float positive=receiver_gradient(0.001f,0.04f);
    float tangent=receiver_gradient(0.0f,0.04f);
    float broken=abs(flat-1000.0f)>0.01f || abs(positive)>0.1f ||
        abs(positive+negative)>1e-5f || tangent!=0.0f ||
        receiver_lift(0.0f,0.1f)!=0.0f || receiver_lift(0.12f,0.8f)!=0.0f ||
        receiver_lift(0.05f,0.02f)<1.0f || receiver_lift(0.4f,0.01f)>0.51f ?1.0f:0.0f;
    result[id.xy]=float4(a,b,c+broken,d);
}
"#
    );
    let format = F::Rgba8Unorm;
    let kernel = ShaderKernel::new(
        ShaderSources {
            hlsl: Some(hlsl.into()),
            metal: None,
        },
        "check_shadow",
        [1; 3],
        vec![ShaderBinding {
            slot: 0,
            name: "result".into(),
            kind: B::WriteTexture(format),
        }],
    )?;
    let pipeline = ShaderPipeline::new(
        vec![ShaderResource::External {
            index: 0,
            kind: R::Texture(format),
        }],
        vec![ShaderPass {
            kernel,
            bindings: vec![(0, 0)],
            dispatch: ShaderDispatch::Groups([1; 3]),
        }],
    )?;
    let mut batch = NativeShaderBatch::new(&ctx);
    let out = batch.overwrite_texture(&ctx.create_texture(1, 1)?)?;
    batch.record(&pipeline, &[out])?;
    batch.batch.readback(out.0)?;
    assert_eq!(batch.submit()?.readback()?[0], [0, 0, 255, 0]);
    ctx.check_validation()?;
    Ok(())
}
