struct Params{uint4 size;};
ConstantBuffer<Params> params:register(b0);
Texture2D<float4> source_map:register(t1);
#ifdef __spirv__
[[vk::image_format("rgba8")]]
#endif
RWTexture2D<float4> resolved:register(u2);
#define READ(at) source_map.Load(int3(at,0))
#define WRITE(value) resolved[p]=value
[numthreads(8,8,1)]
void downsample(uint2 p:SV_DispatchThreadID){
    /* RESOLVE */
}
