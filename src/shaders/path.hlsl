/* CONFIG */
ConstantBuffer<CameraPath> cfg:register(b0);
ByteAddressBuffer objects:register(t1);
#ifdef INLINE_RAYS
RaytracingAccelerationStructure nodes:register(t2);
#else
ByteAddressBuffer nodes:register(t2);
#endif
ByteAddressBuffer faces:register(t3);
ByteAddressBuffer attrs:register(t6);
Texture2D<float4> atlas:register(t7);
#define DATA(b,i) asfloat(b.Load4(16u*(i)))
#ifdef FILTER_PATH
/* PACK */
/* GUIDES */
#else
Texture2D<float4> history:register(t4);
#endif
#ifdef __spirv__
[[vk::image_format("rgba32f")]]
#endif
RWTexture2D<float4> results:register(u5);
#define BITS(x) asuint(x)
#define FETCH(m,p) m.Load(int3(p,0))
#define MIX lerp
#define IMAGE Texture2D<float4>
IMAGE environment_map:register(t8);
IMAGE wave_map:register(t9);
#define STORE(p,c) results[p]=c
#define SCENE_ARGS
#define SCENE_PASS
/* TRANSPORT */
[numthreads(8,8,1)]
void camera_paths(uint2 p:SV_DispatchThreadID){
    /* CAMERA */
}
