Texture2D<float4> base : register(t0);
Texture2D<float4> ui : register(t1);
#ifdef __spirv__
[[vk::image_format("rgba8")]]
#endif
RWTexture2D<float4> result : register(u2);
[numthreads(8,8,1)]
void source_over(uint2 p: SV_DispatchThreadID) {
    uint w,h;
    base.GetDimensions(w,h);
    if (any(p>=uint2(w,h))) return;
    float4 front=ui.Load(int3(p,0));
    // Quantize explicitly. A hardware UNORM store may truncate a channel
    // near a half-step differently from the renderer's RGBA8 compositor.
    float4 over=front+base.Load(int3(p,0))*(1-front.a);
    result[p]=round(over*255.0f)/255.0f;
}
