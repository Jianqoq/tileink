struct Frame { float4x4 camera; uint4 grid; };
ConstantBuffer<Frame> cfg:register(b0);
ByteAddressBuffer sources:register(t1);
RWByteAddressBuffer states:register(u2);
ByteAddressBuffer sprites:register(t3);
RWByteAddressBuffer masks:register(u4);
ByteAddressBuffer bins:register(t5);
Texture2D<float4> scene_map:register(t6);
Texture2D<float4> depth_map:register(t7);
#ifdef __spirv__
[[vk::image_format("rgba8")]]
#endif
RWTexture2D<float4> output_map:register(u8);
#define EMITTER(i) asfloat(sources.Load4((i)*16u))
#define STATE(i,v) states.Store4((i)*16u,asuint(v))
#define SPRITE(i) asfloat(sprites.Load4((i)*16u))
#define CLIP(v) mul(cfg.camera,float4(v,1))
#define MASK(i,v) masks.Store((i)*4u,v)
#define BIN(i) bins.Load((i)*4u)
#define BIT(v) firstbitlow(v)
#define FETCH(t,p) t.Load(int3(p,0))
#define WRITE(p,v) output_map[p]=v
#define MIX lerp
/* SHARED */
[numthreads(64,1,1)]
void simulate(uint index:SV_DispatchThreadID){
/* SIM */
}
[numthreads(8,8,1)]
void bin_particles(uint2 tile:SV_DispatchThreadID){
/* BIN */
}
[numthreads(8,8,1)]
void draw_particles(uint2 pixel:SV_DispatchThreadID){
/* DRAW */
}
