// Gather from the original index prefix or from a precomputed list of unique
// vertex IDs after it. Shading and motion use the original mesh and face IDs.
ByteAddressBuffer mesh_buffers[TI_MESH_SLOTS] : register(t30);
ByteAddressBuffer info : register(t0);
RWByteAddressBuffer positions : register(u1);
#if TI_POSE_TEXTURE
Texture2D<float4> pose_atlas : register(t2);
#endif

[numthreads(8,8,1)]
void cluster_vertices(uint3 group : SV_GroupID, uint lane : SV_GroupIndex) {
    uint corner = (group.x + 65535 * group.y) * 64 + lane;
    uint4 cfg = info.Load4(0);
    if (corner >= cfg.y) return;
    uint vertex = mesh_buffers[cfg.x + 1].Load(4 * (info.Load(16) + corner));
#if TI_POSE_TEXTURE
    uint3 xyz = asuint(pose_atlas.Load(int3((vertex & 255u) * (cfg.z / 16), vertex >> 8, 0)).xyz);
#elif TI_POSE_BUFFER
    uint3 xyz = mesh_buffers[cfg.x + 2].Load3(cfg.z * vertex);
#else
    uint3 xyz = mesh_buffers[cfg.x].Load3(cfg.z * vertex);
#endif
    positions.Store3(cfg.w + 12 * corner, xyz);
}
