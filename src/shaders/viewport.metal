#include <metal_stdlib>
using namespace metal;

struct Vertex { packed_float3 position; packed_float3 normal; float2 uv;
    float4 data [[flat]];
    float3 factors [[flat]]; };
struct Draw { float4x4 clip; float4 x, y, z, tint; };
struct Varying { float4 position [[position]]; float3 normal; float2 uv; };

vertex Varying vertex_main(uint i [[vertex_id]], device const Vertex* vertices [[buffer(0)]],
                           device const Draw* draws [[buffer(1)]], uint instance [[instance_id]]) {
    Draw draw=draws[instance];
    Vertex v=vertices[i];
    return {draw.clip * float4(v.position,1.0),
            float3x3(draw.x.xyz,draw.y.xyz,draw.z.xyz)*float3(v.normal), v.uv,draw.tint,float3(draw.x.w,draw.y.w,draw.z.w)};
}
int address_index(int i, int n, uint mode) {
    if (mode == 0) return clamp(i,0,n-1);
    int period = mode == 1 ? n : n * 2;
    int k = ((i % period) + period) % period;
    return k < n ? k : period - 1 - k;
}
fragment float4 fragment_main(Varying v [[stage_in]], texture2d<float> albedo [[texture(0)]]) {
    constexpr sampler bilinear(coord::normalized, address::clamp_to_edge, filter::linear);
    float4 texel=albedo.sample(bilinear,v.uv);
return texel * float4(v.data.rgb,1.0f)*v.data.a;
}
