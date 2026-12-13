#include <metal_stdlib>
using namespace metal;
kernel void paint_frame(constant uint4& frame [[buffer(0)]],
    texture2d<float, access::write> pixels [[texture(1)]], uint2 p [[thread_position_in_grid]]) {
    if (any(p >= frame.xy)) return;
    float alpha = p.x < frame.x/2 ? 0.5 : 1.0;
    float3 rgb = (frame.z & 1) ? float3(1,0,0) : float3(0,0,1);
    pixels.write(float4(rgb * alpha, alpha), p);
}
