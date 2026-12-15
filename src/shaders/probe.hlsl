struct Grid{float4 lo;float4 hi;float4 info;float4 gain;};
ConstantBuffer<Grid> cfg:register(b0);
ByteAddressBuffer objects:register(t1);
ByteAddressBuffer nodes:register(t2);
ByteAddressBuffer faces:register(t3);
Texture2D<float4> history:register(t4);
#ifdef __spirv__
[[vk::image_format("rgba32f")]]
#endif
RWTexture2D<float4> results:register(u5);
Texture2D<float4> incident:register(t6);
#define DATA(b,i) asfloat(b.Load4(16u*(i)))
#define BITS(x) asuint(x)
#define FETCH(m,x,y) m.Load(int3(x,y,0))
#define STORE(p,c) results[p]=c
RWByteAddressBuffer direct_hits:register(u7);
#define SAVE_DIRECT(i,v) direct_hits.Store4((i)*16u,asuint(v))
#define LOAD_DIRECT(i) asfloat(direct_hits.Load4((i)*16u))
#define SCENE_ARGS
#define SCENE_PASS
#define GRID_ARGS
#define GRID_PASS
/* TRACE */
[numthreads(64,1,1)]
void trace_probes(uint2 p:SV_DispatchThreadID){
/* RAYS */
}
[numthreads(8,4,1)]
void integrate_probes(uint2 p:SV_DispatchThreadID){
/* INTEGRATE */
}
