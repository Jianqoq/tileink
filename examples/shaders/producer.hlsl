struct Frame { uint2 extent; uint number; uint padding; };
ConstantBuffer<Frame> frame : register(b0);
#ifdef __spirv__
[[vk::image_format("rgba8")]]
#endif
RWTexture2D<float4> pixels : register(u1);
[numthreads(8,8,1)]
void paint_frame(uint2 p : SV_DispatchThreadID) {
    if (any(p >= frame.extent)) return;
    float alpha = p.x < frame.extent.x/2 ? 0.5 : 1.0;
    float3 rgb = (frame.number & 1) ? float3(1,0,0) : float3(0,0,1);
    pixels[p] = float4(rgb * alpha, alpha);
}
