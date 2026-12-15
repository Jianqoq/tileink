struct FrameRays{float4 lo;float4 size;float4 sun;float4 power;float4 cx;float4 cy;float4 cz;float4 cw;float4 px;float4 py;float4 pz;float4 pw;float4 sea;float4 counts;float4 volume;float4 lamps[16];};
ConstantBuffer<FrameRays> cfg:register(b0);
ByteAddressBuffer objects:register(t1);
#ifdef INLINE_RAYS
RaytracingAccelerationStructure nodes:register(t2);
#else
ByteAddressBuffer nodes:register(t2);
#endif
ByteAddressBuffer faces:register(t3);
#define IMAGE Texture2D<float4>
IMAGE depth:register(t4);
IMAGE normals:register(t5);
#ifdef __spirv__
[[vk::image_format("rgba16f")]]
#endif
RWTexture2D<float4> velocities:register(u6);
#ifdef __spirv__
[[vk::image_format("NORMAL_FORMAT")]]
#endif
RWTexture2D<float4> directions:register(u7);
#ifdef __spirv__
[[vk::image_format("rgba16f")]]
#endif
RWTexture2D<float4> view_depth:register(u8);
#ifdef __spirv__
[[vk::image_format("rgba16f")]]
#endif
RWTexture2D<float4> penumbra:register(u9);
#ifdef __spirv__
[[vk::image_format("rgba16f")]]
#endif
RWTexture2D<float4> diffuse_light:register(u10);
#ifdef __spirv__
[[vk::image_format("rgba16f")]]
#endif
RWTexture2D<float4> specular_light:register(u11);
#ifdef RECONSTRUCT_HDR
#ifdef __spirv__
[[vk::image_format("rgba16f")]]
#endif
RWTexture2D<float4> spec_hit:register(u12);
#ifdef __spirv__
[[vk::image_format("rgba16f")]]
#endif
RWTexture2D<float4> diff_hit:register(u13);
#endif
#ifdef TRACED_WATER
#ifdef RECONSTRUCT_HDR
IMAGE waves:register(t14);
#else
IMAGE waves:register(t12);
#endif
#endif
#define DATA(b,i) asfloat(b.Load4(16u*(i)))
#define BITS(x) asuint(x)
#define READ(m,p) m.Load(int3(p,0))
#define WRITE(m,p,c) m[p]=c
#define SCENE_ARGS
#define SCENE_PASS
#define MIX lerp
/* RAY LIB */
[numthreads(8,8,1)]
void secondary(uint2 id:SV_DispatchThreadID){
    /* TRACE */
}
