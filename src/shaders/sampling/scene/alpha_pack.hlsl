// Level-zero atlas rectangles are linear and can cross source rows.
// Store a 2x2 repeating footprint per texel, with no hardware filtering.
cbuffer Params : register(b0) { uint4 rect; };
Texture2D<float4> source : register(t1);
#ifdef __spirv__
[[vk::image_format("rgba8")]]
#endif
RWTexture2D<float4> taps : register(u2);

[numthreads(8,8,1)]
void main(uint2 p : SV_DispatchThreadID){
    if(any(p>=rect.zw))return;
    uint2 b=(p+1u)&(rect.zw-1u);
    uint4 at=rect.x+uint4(p.x,b.x,p.x,b.x)+uint4(p.y,p.y,b.y,b.y)*rect.z;
    uint w,h;
    source.GetDimensions(w,h);
    uint4 x=at&(w-1u),y=(at>>firstbitlow(w))+rect.y;
    float4 a;
    [unroll]for(uint k=0;k<4;k++)a[k]=source.Load(int3(x[k],y[k],0)).a;
    taps[p]=a;
}
