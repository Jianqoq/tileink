ByteAddressBuffer vertices : register(t0);
#ifdef __spirv__
[[vk::image_format("rgba32f")]]
#endif
RWTexture2D<float4> atlas : register(u1);

[numthreads(8,8,1)]
void pose_atlas(uint3 group : SV_GroupID, uint lane : SV_GroupIndex) {
    uint width, height;
    atlas.GetDimensions(width, height);
    uint x = group.x * 64 + lane;
    atlas[uint2(x, group.y)] = asfloat(vertices.Load4((group.y * width + x) * 16));
}
