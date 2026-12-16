ConstantBuffer<TiBudget> settings:register(b0);
Texture2D<float4> observations:register(t1);
#if TI_HISTORY
Texture2D<float4> previous:register(t3);
#define TI_PREV(q) previous.Load(int3(q,0))
#endif
#if TI_FIELD
Texture2D<float4> flow:register(t4);
#define TI_MOTION flow.Load(int3(p,0))
#endif
#if TI_CONTROL
Texture2D<float4> target_map:register(t5);
#define TI_TARGET target_map.Load(int3(0,0,0)).x
#endif
#ifdef __spirv__
[[vk::image_format("rgba32f")]]
#endif
RWTexture2D<float4> destination:register(u2);
groupshared float2 tree[128];
groupshared uint counts[128];
#define TI_SYNC GroupMemoryBarrierWithGroupSync()
#define TI_OBS(q) observations.Load(int3(q,0))
#define TI_OUT(x) destination[p]=x
[numthreads(8,8,1)]
void allocate_samples(uint2 p:SV_DispatchThreadID,uint lane:SV_GroupIndex){
