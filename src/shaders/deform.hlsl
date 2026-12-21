Texture2D<float4> bind_map : register(t0);
cbuffer pose : register(b1) { float4 params[TI_POSE_ROWS]; };
#if TI_LINEAR
RWByteAddressBuffer stream_out : register(u2);
#define STORE(at,v) stream_out.Store4(16u * ((at).y * 768u + (at).x), asuint(v))
#else
#ifdef __spirv__
[[vk::image_format("rgba32f")]]
#endif
RWTexture2D<float4> stream_out : register(u2);
#define STORE(at,v) stream_out[at]=v
#endif
ByteAddressBuffer palette : register(t3);
#define PALETTE(i) asfloat(palette.Load4(16u*(i)))
#define POSE(i) params[i]
#define BIND(i) bind_map.Load(int3((i)%1024u,(i)/1024u,0))
[numthreads(64,1,1)]
void deform(uint2 tid:SV_DispatchThreadID){
/* KERNEL */
}
