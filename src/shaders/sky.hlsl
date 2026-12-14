#define IMAGE Texture2D<float4>
#define FETCH(img,p) img.Load(int3(p,0))
#define MIX lerp
#define REVERSE_BITS reversebits
/* COMMON */
ConstantBuffer<Solar> solar : register(b0);
IMAGE input_map : register(t1);
#ifdef __spirv__
[[vk::image_format("rgba32f")]]
#endif
RWTexture2D<float4> output_map : register(u2);
[numthreads(8,8,1)]
void sky_radiance(uint2 p:SV_DispatchThreadID){output_map[p]=float4(inscatter(solar,sky_direction(p,512)),1);}
[numthreads(8,8,1)]
void sky_filter(uint2 p:SV_DispatchThreadID){output_map[p]=convolve_sky(input_map,p);}
ConstantBuffer<CloudView> window_cfg : register(b3);
[numthreads(8,8,1)]
void cloud_view(uint2 p:SV_DispatchThreadID){output_map[p]=visible_radiance(window_cfg,p);}
