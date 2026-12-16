ConstantBuffer<TiParams> settings:register(b0);
#if TI_ALLOCATED
Texture2D<float4> allocation:register(t3);
#endif
#if TI_ALGORITHMS & 4
Texture2D<float4> ti_mask:register(t1);
#endif
#ifdef __spirv__
[[vk::image_format("rgba32f")]]
#endif
RWTexture2D<float4> destination:register(u2);
[numthreads(8,8,1)]
void sample_grid(uint2 p:SV_DispatchThreadID){
    if(all(p<settings.region.xy)){
        TiParams c=settings;
#if TI_ALLOCATED
        c.address.w=uint(allocation.Load(int3(p,0)).x);
#endif
        destination[p]=ti_measure(p,c TI_STBN_USE);
    }
}
