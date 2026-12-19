Texture2D<float4> pose_atlas : register(t0);
RWByteAddressBuffer vertices : register(u1);

// Each padded row holds 256 vertices with two or three float4s apiece.
// Linear lanes write contiguous texels, including padding, without repacking.
[numthreads(8,8,1)]
void scene_pose(uint3 group : SV_GroupID, uint lane : SV_GroupIndex) {
    uint width, height;
    pose_atlas.GetDimensions(width, height);
    uint x = group.x * 64 + lane;
    vertices.Store4((group.y * width + x) * 16, asuint(pose_atlas.Load(int3(x, group.y, 0))));
}
