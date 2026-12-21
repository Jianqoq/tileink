// Authoring counterpart: scripts/blender/wind_trees/wind.py (Z up).
Texture2D<float4> rest : register(t0);
cbuffer controls : register(b1) {
    float4 wind;  // direction.xy, time (radians), strength * flex
    float4 blade; // flutter * strength, point count
};
float3 wind_point(uint2 p) {
    float4 stem = rest.Load(int3(p, 0));
    float3 r = 0;
#if TI_BLADES
    float4 arm = rest.Load(int3(p + uint2(1024,0), 0));
    r = arm.xyz;
#endif
    float3 pivot = stem.xyz - r;
    float h = max(0, pivot.z - 0.18);
    float tail = stem.w * 0.078;
    float sway = h * h * 0.0024 + tail;
    float gust = h * 0.0038 + tail * 0.43;
    float d = dot(pivot.xy, wind.xy);
    float t = wind.z;
    float u = sin(t - 0.31 * d) * sway + sin(5 * t - 1.13 * d) * gust;
    float v = sin(2 * t - 0.52 * d) * sway * 0.39;
    float3 offset = float3((wind.xy * u + float2(-wind.y, wind.x) * v) * wind.w, 0);
#if TI_BLADES
#if TI_AXIS_TABLE
    uint index = uint(arm.w);
    uint row = ((uint(blade.y) + 1023u) >> 10u) + (index >> 11u);
    float3 axis = rest.Load(int3(index & 2047u, row, 0)).xyz;
#else
    float3 axis = rest.Load(int3(p + uint2(2048,0), 0)).xyz;
#endif
    float delay = dot(pivot, float3(4.8, -5.04, 3.1));
    float angle = (sin(13 * t - delay) + sin(21 * t + 0.74 * delay) * 0.42) * 0.24 * blade.x;
    float s, c;
    sincos(angle, s, c);
    float3 rotated = r * c + cross(axis, r) * s + axis * (dot(axis, r) * (1 - c));
    offset += rotated - r;
#endif
    return stem.xyz + offset;
}
