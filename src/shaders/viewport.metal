#include <metal_stdlib>
using namespace metal;

struct Vertex { packed_float3 position; packed_float3 normal; float2 uv; };
struct Draw { float4x4 clip; float4 x, y, z, tint; };
struct Varying { float4 position [[position]]; float3 normal; float2 uv; };

vertex Varying vertex_main(uint i [[vertex_id]], device const Vertex* vertices [[buffer(0)]],
                           constant Draw& draw [[buffer(1)]]) {
    Vertex v=vertices[i];
    return {draw.clip * float4(v.position,1.0),
            float3x3(draw.x.xyz,draw.y.xyz,draw.z.xyz)*float3(v.normal), v.uv};
}
int address_index(int i, int n, uint mode) {
    if (mode == 0) return clamp(i,0,n-1);
    int period = mode == 1 ? n : n * 2;
    int k = ((i % period) + period) % period;
    return k < n ? k : period - 1 - k;
}
fragment float4 fragment_main(Varying v [[stage_in]], texture2d<float> albedo [[texture(0)]],
                              constant Draw& draw [[buffer(1)]]) {
    constexpr sampler bilinear(coord::normalized, address::clamp_to_edge, filter::linear);
    float4 texel=albedo.sample(bilinear,v.uv);
    if (draw.x.w >= 2.0) {
        uint flags = uint(draw.x.w) / 8;
        float mode = draw.x.w - float(flags * 8);
        if (flags != 0) {
            int w=albedo.get_width(), h=albedo.get_height();
            float2 p=v.uv*float2(w,h)-0.5;
            int2 i=int2(floor(p));
            uint2 lo=uint2(address_index(i.x,w,flags%3),address_index(i.y,h,flags/3));
            uint2 hi=uint2(address_index(i.x+1,w,flags%3),address_index(i.y+1,h,flags/3));
            float2 f=fract(p);
            texel=mix(mix(albedo.read(lo),albedo.read(uint2(hi.x,lo.y)),f.x),
                      mix(albedo.read(uint2(lo.x,hi.y)),albedo.read(hi),f.x),f.y);
        }
        if (texel.a <= 0.0 || texel.a < draw.tint.a) discard_fragment();
        if (mode == 6.0) return float4(draw.tint.rgb, 1);
        if (mode == 2.0) return float4(texel.rgb / texel.a * draw.tint.rgb, 1);
        if (mode == 3.0 || mode == 5.0) {
            float3 n = v.normal / max(dot(abs(v.normal), float3(1)), 1e-20f);
            float2 oct = n.z >= 0 ? n.xy : (1.0 - abs(n.yx)) * float2(n.x < 0 ? -1 : 1, n.y < 0 ? -1 : 1);
            float2 factors=float2(draw.y.w, draw.z.w);
            return float4(oct * 0.5 + 0.5,mode == 5.0 ? factors*texel.gb : factors);
        }
        uint z = uint(round(saturate(v.position.z) * 16777215.0));
        return float4(float3(z & 255, (z >> 8) & 255, z >> 16) / 255.0, 1.0);
    }
    float brightness=0.2+0.8*saturate(dot(normalize(v.normal), float3(draw.x.w,draw.y.w,draw.z.w)));
    return float4(texel.rgb * draw.tint.rgb * brightness, texel.a)*draw.tint.a;
}
