struct Params{uint3 extent;float width;};
ConstantBuffer<Params> params:register(b0);
ByteAddressBuffer segments:register(t1);
ByteAddressBuffer tiles:register(t2);
Texture2D<float4> scene_map:register(t3);
Texture2D<float4> depth_map:register(t4);
#ifdef __spirv__
[[vk::image_format("rgba8")]]
#endif
RWTexture2D<float4> out_map:register(u5);
#define DATA(i) asfloat(segments.Load4((i)*16u))
#define TILE(i) tiles.Load((i)*4u)
#define DEPTH_SIZE(v) depth_map.GetDimensions(v.x,v.y)
#define READ_Z(at) depth_map.Load(int3(at,0))
#define READ(t) t.Load(int3(p,0))
#define WRITE(v) out_map[p]=v
#define MIX lerp
[numthreads(8,8,1)]
void draw_curves(uint2 p:SV_DispatchThreadID){
/* DRAW */
}
