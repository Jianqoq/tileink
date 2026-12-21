#ifdef __spirv__
[[vk::image_format("rgba32f")]]
#endif
RWTexture2D<float4> moved : register(u2);

[numthreads(64, 1, 1)]
void wind_position(uint2 p : SV_DispatchThreadID) {
    if (p.y * 1024 + p.x >= (uint)blade.y) {
        moved[p] = 0;
        return;
    }
    moved[p] = float4(wind_point(p), 1);
}
