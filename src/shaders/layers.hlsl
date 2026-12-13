#define MIX lerp
/* COMMON */
struct Parameters {uint4 data;};
ConstantBuffer<Parameters> config : register(b0);
Texture2D<float4> front_map : register(t1);
Texture2D<float4> back_map : register(t2);
#ifdef __spirv__
[[vk::image_format("rgba16f")]]
#endif
RWTexture2D<float4> accum_map : register(u3);
#ifdef __spirv__
[[vk::image_format("rgba8")]]
#endif
RWTexture2D<float4> result_map : register(u4);
[numthreads(8,8,1)]
void accumulate_layer(uint2 p:SV_DispatchThreadID){
    if(any(p>=config.data.xy))return;
    float4 back=back_map.Load(int3(p,0));
    accum_map[p]=config.data.z==0?back:layer_over(front_map.Load(int3(p,0)),back);
}
[numthreads(8,8,1)]
void finish_layers(uint2 p:SV_DispatchThreadID){
    if(any(p>=config.data.xy))return;
    float4 rgba=layer_over(front_map.Load(int3(p,0)),back_map.Load(int3(p,0)));
    result_map[p]=layer_display(rgba,config.data.z!=0,asfloat(config.data.w));
}
