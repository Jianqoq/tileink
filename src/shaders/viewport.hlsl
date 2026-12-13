// The same 128-byte block fits Vulkan's minimum push-constant limit
// and DX12 root constants. Matrices use column-major vectors.
struct Draw {
    float4x4 clip;
    float4 normal_x, normal_y, normal_z;
    float4 tint;
};
#ifdef __spirv__
[[vk::push_constant]]
#endif
ConstantBuffer<Draw> draw : register(b0);
Texture2D<float4> albedo : register(t0);

struct Vertex {
    float3 position : POSITION;
    float3 normal : NORMAL;
    float2 uv : TEXCOORD0;
};
struct Varying {
    float4 position : SV_Position;
    float2 uv : TEXCOORD0;
    float3 normal : NORMAL;
};

Varying vertex_main(Vertex v) {
    Varying o;
    o.position = mul(draw.clip, float4(v.position, 1));
    o.normal = v.normal.x * draw.normal_x.xyz + v.normal.y * draw.normal_y.xyz + v.normal.z * draw.normal_z.xyz;
    o.uv = v.uv;
    return o;
}
int address(int i, int n, uint mode) {
    if (mode == 0) return clamp(i,0,n-1);
    int period = mode == 1 ? n : n * 2;
    int k = ((i % period) + period) % period;
    return k < n ? k : period - 1 - k;
}
float4 fragment_main(Varying v) : SV_Target {
    uint w, h;
    albedo.GetDimensions(w, h);
    // Center-aligned bilinear clamp also works for a one-texel material.
    float2 p = clamp(v.uv * float2(w,h) - 0.5, 0.0, float2(w-1,h-1));
    int2 lo = int2(p);
    int2 hi = min(lo + 1, int2(w-1,h-1));
    uint flags = uint(max(0.0,draw.normal_x.w)) / 8;
    if (flags != 0) {
        p = v.uv * float2(w,h) - 0.5;
        int2 i = int2(floor(p));
        lo = int2(address(i.x,w,flags%3),address(i.y,h,flags/3));
        hi = int2(address(i.x+1,w,flags%3),address(i.y+1,h,flags/3));
    }
    float2 f = frac(p);
    float4 texel = lerp(
        lerp(albedo.Load(int3(lo,0)), albedo.Load(int3(hi.x,lo.y,0)), f.x),
        lerp(albedo.Load(int3(lo.x,hi.y,0)), albedo.Load(int3(hi,0)), f.x), f.y);
    float3 light = float3(draw.normal_x.w, draw.normal_y.w, draw.normal_z.w);
    // Deferred draws share the same alpha test in all camera and light passes.
    if (light.x >= 2.0) {
        light.x -= float(flags * 8);
        if (texel.a <= 0.0 || texel.a < draw.tint.a) discard;
        if (light.x == 6.0) return float4(draw.tint.rgb, 1);
        if (light.x == 2.0) return float4(texel.rgb / texel.a * draw.tint.rgb, 1);
        if (light.x == 3.0 || light.x == 5.0) {
            if (light.x == 5.0) light.yz *= texel.gb;
            float3 n = v.normal / max(dot(abs(v.normal), float3(1,1,1)), 1e-20);
            float2 oct = n.z >= 0 ? n.xy : (1.0 - abs(n.yx)) * float2(n.x < 0 ? -1 : 1, n.y < 0 ? -1 : 1);
            return float4(oct * 0.5 + 0.5, light.yz);
        }
        // Retain 24 depth bits and an explicit coverage channel. The far
        // plane and a cleared texel must remain distinguishable.
        uint z = uint(round(saturate(v.position.z) * 16777215.0));
        return float4(float3(z & 255, (z >> 8) & 255, z >> 16) / 255.0, 1.0);
    }
    float brightness = 0.2 + 0.8 * saturate(dot(normalize(v.normal), light));
    return float4(texel.rgb * draw.tint.rgb * brightness, texel.a) * draw.tint.a;
}
