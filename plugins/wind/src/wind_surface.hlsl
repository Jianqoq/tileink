#if !TI_TILED
Texture2D<float4> moved : register(t0);
Texture2D<float4> fans : register(t1);
#endif
Texture2D<float4> mapping : register(t2);
#if TI_LINEAR
RWByteAddressBuffer pose_out : register(u3);
#else
#ifdef __spirv__
[[vk::image_format("rgba32f")]]
#endif
RWTexture2D<float4> pose_out : register(u3);
#endif

void write_vertex(uint2 p, float4 position, float4 normal) {
#if TI_LINEAR
    uint address = 32u * (256u * p.y + p.x);
    pose_out.Store4(address, asuint(position));
    pose_out.Store4(address + 16u, asuint(normal));
#else
    uint2 q = uint2(2 * p.x, p.y);
    pose_out[q] = position;
    pose_out[q + uint2(1,0)] = normal;
#endif
}

#if TI_TILED
groupshared float3 cache[TI_TILED];
float3 point_at(uint id) { return cache[id]; }
[numthreads(256, 1, 1)]
#else
float3 point_at(uint id) {
    return moved.Load(int3(id & 1023u, id >> 10, 0)).xyz;
}

[numthreads(64, 1, 1)]
#endif
void wind_surface(uint2 p : SV_DispatchThreadID) {
    uint4 info = uint4(mapping.Load(int3(p, 0)));
#if TI_TILED
    // Even lanes with no output may load points for a neighboring vertex.
    uint span = (info.y >> 9u) & 1023u;
    for (uint i = p.x; i < span; i += 256) {
        uint k = info.x + i;
        cache[i] = wind_point(uint2(k & 1023u, k >> 10u));
    }
    GroupMemoryBarrierWithGroupSync();
    uint2 packed = info.zw;
    info.x = info.y & 511u;
    info.z = info.y >> 19;
    const uint begin = 0;
#else
    uint begin = 2 * info.y + info.w;
    float4 pair = 0;
#endif
    if (!info.z) {
        write_vertex(p, 0, 0);
        return;
    }
    float3 x = point_at(info.x);
    float3 sum = 0;
    // Angle-weighted vertex normals use the complete authored one-ring,
    // including opposite sides of UV seams, materials and stream splits.
    [loop] for (uint j = begin; j < begin + info.z; ++j) {
#if TI_TILED
        uint code = (j < 3 ? packed.x : packed.y) >> (8 * (j % 3));
        uint2 edge = info.x + uint2(code & 15u, (code >> 4u) & 15u) - 8u;
#else
        // One texel stores two edges. A fan can start in the second half.
        if (j == begin || (j & 1u) == 0u)
            pair = fans.Load(int3((j >> 1) & 1023u, j >> 11, 0));
        uint2 edge = uint2((j & 1u) ? pair.zw : pair.xy);
#endif
        float3 a = point_at(edge.x) - x;
        float3 b = point_at(edge.y) - x;
        float3 n = cross(a, b);
        float n2 = dot(n,n);
        if (n2 > 0) {
            float angle = atan2(sqrt(n2), dot(a,b));
            sum += n * (angle * rsqrt(n2));
        }
    }
    float len2 = dot(sum,sum);
    float3 normal = len2 > 0 ? sum * rsqrt(len2) : float3(0,0,1);
    write_vertex(p, float4(x, 1), float4(normal, 0));
}
