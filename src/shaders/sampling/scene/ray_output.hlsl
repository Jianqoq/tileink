// Keep linear radiance until reconstruction has consumed the full HDR range.
cbuffer Params:register(b0){float4 settings;};
Texture2D<float4> source:register(t1);
#ifdef __spirv__
[[vk::image_format("rgba8")]]
#endif
RWTexture2D<float4> display:register(u2);
[numthreads(8,8,1)]
void main(uint2 p:SV_DispatchThreadID){
    uint w,h;source.GetDimensions(w,h);
    if(p.x>=w || p.y>=h)return;
    float3 c=clamp(source[p].rgb,0,65504);
    c*=exp2(settings.x);
    c=saturate((c*(2.51*c+0.03))/(c*(2.43*c+0.59)+0.14));
    display[p]=float4(lerp(12.92*c,1.055*pow(c,1.0/2.4)-0.055,step(0.0031308,c)),1);
}
