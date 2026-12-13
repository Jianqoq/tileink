#define IMAGE Texture2D<float4>
#define FETCH(img,p) img.Load(int3(p,0))
#define MIX lerp
#define TRANSFORM(m,v) mul(m,v)
#define MOTION_TABLE ByteAddressBuffer
#define COL(t,i,k) asfloat(t.Load4((i)*80+(k)*16))
#define PREVIOUS_SLOT(t,i) t.Load((i)*80+64)
/* COMMON */
ConstantBuffer<Params> params : register(b0);
IMAGE scene_map : register(t1);
IMAGE depth_map : register(t2);
IMAGE normal_map : register(t3);
IMAGE glow_map : register(t5);
IMAGE id_map : register(t7);
MOTION_TABLE transforms : register(t8);
IMAGE pose_delta : register(t9);
#ifdef __spirv__
[[vk::image_format("rgba16f")]]
#endif
RWTexture2D<float4> hdr_out : register(u4);
#ifdef __spirv__
[[vk::image_format("rgba8")]]
#endif
RWTexture2D<float4> final_out : register(u6);
[numthreads(8,8,1)]
void illuminate(uint2 p:SV_DispatchThreadID){
    if(any(p>=uint2(params.extent.xy)))return;
    hdr_out[p]=scatter(int2(p),params,scene_map,depth_map,normal_map);
}
[numthreads(8,8,1)]
void bright_rows(uint2 p:SV_DispatchThreadID){
    if(any(p>=uint2(params.extent.xy)))return;
    hdr_out[p]=highlight(int2(p),params,scene_map);
}
[numthreads(8,8,1)]
void expose(uint2 p:SV_DispatchThreadID){
    if(any(p>=uint2(params.extent.xy)))return;
    final_out[p]=lens(int2(p),params,scene_map,depth_map,glow_map,float2(0,0));
}
[numthreads(8,8,1)]
void expose_motion(uint2 p:SV_DispatchThreadID){
    if(any(p>=uint2(params.extent.xy)))return;
    final_out[p]=lens(int2(p),params,scene_map,depth_map,glow_map,velocity(int2(p),params,depth_map,id_map,transforms,pose_delta));
}
