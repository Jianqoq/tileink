#define IMAGE Texture2D<float4>
#define FETCH(img,p) img.Load(int3(p,0))
#define MIX lerp
#define TRANSFORM(m,v) mul(m,v)
#define MOTION_TABLE ByteAddressBuffer
#define COL(t,i,k) asfloat(t.Load4((i)*80+(k)*16))
#define PREVIOUS_SLOT(t,i) t.Load((i)*80+64)
/* COMMON */
ConstantBuffer<Params> params : register(b0);
IMAGE current_map : register(t1);
IMAGE depth_map : register(t2);
IMAGE history_map : register(t3);
IMAGE prior_depth : register(t4);
IMAGE object_map : register(t5);
IMAGE prior_objects : register(t6);
IMAGE pose_delta : register(t9);
MOTION_TABLE transforms : register(t7);
IMAGE edge_map : register(t2);
IMAGE lookup_map : register(t3);
IMAGE weight_map : register(t4);
#ifdef __spirv__
[[vk::image_format("rgba8")]]
#endif
RWTexture2D<float4> spatial_out : register(u2);
#ifdef __spirv__
[[vk::image_format("rgba8")]]
#endif
RWTexture2D<float4> edge_out : register(u2);
#ifdef __spirv__
[[vk::image_format("rgba8")]]
#endif
RWTexture2D<float4> weight_out : register(u4);
#ifdef __spirv__
[[vk::image_format("rgba8")]]
#endif
RWTexture2D<float4> blend_out : register(u5);
#ifdef __spirv__
[[vk::image_format("rgba8")]]
#endif
RWTexture2D<float4> temporal_out : register(u8);
#define ENTRY(name) [numthreads(8,8,1)] void name(uint2 p: SV_DispatchThreadID)
#define BOUNDS int2 dims=int2(params.extent.xy); if(any(p>=params.extent.xy))return
ENTRY(spatial) {
    BOUNDS;
    spatial_out[p]=fxaa(current_map,int2(p),dims);
}
ENTRY(detect_edges) {
    BOUNDS;
    edge_out[p]=edge_mask(current_map,int2(p),dims);
}
ENTRY(calculate_weights) {
    BOUNDS;
    weight_out[p]=blend_weights(edge_map,lookup_map,int2(p),dims);
}
ENTRY(blend_neighbors) {
    BOUNDS;
    blend_out[p]=neighborhood(current_map,weight_map,int2(p),dims);
}
ENTRY(temporal) {
    BOUNDS;
    temporal_out[p]=temporal_sample(int2(p),params,current_map,depth_map,history_map,prior_depth,object_map,prior_objects,transforms,pose_delta);
}
