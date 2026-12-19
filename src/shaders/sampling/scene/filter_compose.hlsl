Texture2D<float4> combined:register(t0);
Texture2D<float4> lobes:register(t1);
Texture2D<float4> tint:register(t2);
Texture2D<float4> filtered:register(t3);
#if !RR
Texture2D<float4> gloss:register(t4);
#endif
#ifdef __spirv__
[[vk::image_format("rgba32f")]]
#endif
RWTexture2D<float4> result:register(OUTPUT);
float3 unpack_signal(float3 c){
#if RELAX
    return max(0,c);
#else
    float t=c.x-c.z;
    return max(float3(t+c.y,c.x+c.z,t-c.y),0);
#endif
}
[numthreads(8,8,1)]
void compose(uint2 p:SV_DispatchThreadID){
    uint w,h;combined.GetDimensions(w,h);
    if(p.x>=w||p.y>=h)return;
    float4 src=combined[p];
#if RR
    float3 value=tint[p].w>0?src.rgb:filtered[p].rgb;
#else
    float4 base=tint[p];
    float3 direct=lobes[p+uint2(0,5*h)].rgb;
    float3 value=direct+base.rgb*unpack_signal(filtered[p].rgb)+unpack_signal(gloss[p].rgb);
    if(base.w<=0)value=src.rgb;
    else if(base.w<1){
        float4 layer=lobes[p+uint2(0,6*h)];
        value=layer.rgb+abs(layer.w)*value;
    }
#endif
    result[p]=float4(value,src.w);
}
