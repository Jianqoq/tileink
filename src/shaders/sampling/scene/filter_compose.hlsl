Texture2D<float4> combined:register(t0);
#if !DIRECT_NRD
Texture2D<float4> lobes:register(t1);
#endif
Texture2D<float4> tint:register(t2);
Texture2D<float4> filtered:register(t3);
#if DAYLIGHT
cbuffer Film:register(b4){float4 displacement;};
// Cubic B-spline weights, integrating a quadratic basis over the pixel.
// Partition of unity includes empty samples, which carry zero sunlight.
// Normalizing over lit samples alone would brighten moving silhouettes.
float4 ti_coverage_weights(float t){
    float r=1-t;
    return float4(r*r*r,4-6*t*t+3*t*t*t,4-6*r*r+3*r*r*r,t*t*t)/6;
}
float3 ti_sunlight(int2 p,int2 size){
    uint w,h;
    lobes.GetDimensions(w,h);
    int tag_offset=int(h)-size.y;
    float2 frac_pixel=frac(displacement.xy);
    float4 wx=ti_coverage_weights(frac_pixel.x);
    float4 wy=ti_coverage_weights(frac_pixel.y);
    int2 start=p+int2(floor(displacement.xy))-1;
    float3 sum=0;
    [unroll]for(int y=0;y<4;y++){
        float3 row=0;
        [unroll]for(int x=0;x<4;x++){
            int2 q=clamp(start+int2(x,y),0,size-1);
            float4 target=lobes[q+int2(0,tag_offset)];
            row+=wx[x]*(target.x<0?target.yzw:0);
        }
        sum+=wy[y]*row;
    }
    return sum;
}
#elif !RR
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
#if DAYLIGHT
    float3 value=filtered[p].rgb+ti_sunlight(p,int2(w,h));
#elif RR
    float3 value=tint[p].w>0?src.rgb:filtered[p].rgb;
#else
    float4 base=tint[p];
#if DIRECT_NRD
    // The single-sample path excludes emitters and unlit materials.
    // Visible sky uses the combined sample via base.w below.
    float3 direct=0;
#else
    float3 direct=lobes[p+uint2(0,5*h)].rgb;
#endif
    float3 value=direct+base.rgb*unpack_signal(filtered[p].rgb)+unpack_signal(gloss[p].rgb);
    if(base.w<=0)value=src.rgb;
#if !DIRECT_NRD
    else if(base.w<1){
        float4 layer=lobes[p+uint2(0,6*h)];
        value=layer.rgb+abs(layer.w)*value;
    }
#endif
#endif
    result[p]=float4(value,src.w);
}
