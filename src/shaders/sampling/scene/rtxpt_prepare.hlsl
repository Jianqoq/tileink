// RTXPT's reflection-motion configuration. All inputs describe the same
// camera sample. The only radiance source is the full scene-linear result.
cbuffer Params : register(b0){
    float2 jitter_delta, sample_offset;
    row_major float4x4 clip_to_world, previous_clip;
};
Texture2D<float4> layers : register(t1);
Texture2D<float4> combined : register(t2);
#ifdef __spirv__
#define MV [[vk::image_format("rg16f")]]
#define PACKED [[vk::image_format("rgba16f")]]
#define DEPTH [[vk::image_format("r32f")]]
#else
#define MV
#define PACKED
#define DEPTH
#endif
MV RWTexture2D<float2> motion_out : register(u3);
PACKED RWTexture2D<float4> normal_out : register(u4);
DEPTH RWTexture2D<float> depth_out : register(u5);
PACKED RWTexture2D<float4> diffuse_out : register(u6);
PACKED RWTexture2D<float4> specular_out : register(u7);
PACKED RWTexture2D<float4> hdr_out : register(u8);
MV RWTexture2D<float2> reflection_out : register(u9);

[numthreads(8,8,1)]
void prepare(uint2 p : SV_DispatchThreadID){
    uint w,h;
    combined.GetDimensions(w,h);
    if(p.x>=w || p.y>=h)return;
    uint2 row=uint2(0,h);
    float3 color=max(0,combined[p].rgb);
    float4 normal=layers[p];
    float4 diffuse=layers[p+row];
    float4 receiver=layers[p+2*row];
    uint3 packed=asuint(diffuse.rgb);
    float3 lo=f16tof32(packed&65535u),hi=f16tof32(packed>>16u);
    diffuse.rgb=float3(lo.x,hi.x,lo.y);
    float3 specular=float3(hi.y,lo.z,hi.z);
    float4 flow=layers[p+3*row];
    uint gb=asuint(receiver.w);
    if((gb&0x80000000u)!=0){
        uint sr=asuint(normal.w);
        normal.w=f16tof32(sr&65535u);
        color=max(0,color-f16tof32(uint3(sr>>16u,gb&65535u,(gb>>16u)&32767u)));
    }else if(gb==0){
        // Sky and unlit primary hits have stable radiance and no BSDF.
        float3 stable=sqrt(color/(1+max(color.r,max(color.g,color.b))));
        float mean=dot(stable,1.f/3.f);
        diffuse.rgb=lerp(stable,0.5f,0.2f)*mean/(sqrt(mean)+1e-7f);
        normal=float4(0,0,1,0);
    }
    if(dot(diffuse.rgb+specular.rgb,1.f/3.f)<1e-4f)diffuse.rgb+=1e-4f;
    float2 size=float2(w,h);
    float2 surface=(flow.xy+jitter_delta)/size;
    float2 reflection=surface;
    // Positive distance is committed only at the end of a sampled glossy
    // chain. A path terminated in flight must fall back to surface motion.
    if(receiver.w==2.f){
        // Both virtual receivers came from the same primary sample. The
        // blended guide roughness includes the surface behind the pane.
        reflection=(receiver.xy+jitter_delta)/size;
    }else if(flow.z==0 && flow.w>0.001f && normal.w<0.25f){
        float2 screen=(float2(p)+0.5f+sample_offset)/size;
        float2 ndc=(screen-0.5f)*float2(2,-2);
        float4 a=mul(clip_to_world,float4(ndc,1,1));
        float4 b=mul(clip_to_world,float4(ndc,0,1));
        float3 ray=normalize(b.xyz*a.w-a.xyz*b.w);
        float4 q=mul(previous_clip,float4(receiver.xyz+ray*flow.w,1));
        if(q.w>0 && all(isfinite(q)))reflection=q.xy/q.w*float2(0.5f,-0.5f)+0.5f-screen;
    }
    float4 uv=float4(surface,reflection);
    motion_out[p]=all(isfinite(uv.xy))?clamp(uv.xy,-65504,65504):0;
    reflection_out[p]=all(isfinite(uv.zw))?clamp(uv.zw,-65504,65504):0;
    normal_out[p]=normal;
    depth_out[p]=saturate(diffuse.w);
    diffuse_out[p]=float4(diffuse.rgb,1);
    specular_out[p]=float4(specular.rgb,1);
    hdr_out[p]=float4(color*(65504.f/max(65504.f,max(color.r,max(color.g,color.b)))),1);
}
