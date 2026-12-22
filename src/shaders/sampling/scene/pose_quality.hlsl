// One job is one indexed landmark. Use the same index prefix and current
// pose stream as the ray hit shader, including shared multi-level poses.
ByteAddressBuffer mesh_buffers[TI_MESH_SLOTS] : register(t30);
ByteAddressBuffer landmarks : register(t0);
RWByteAddressBuffer positions : register(u1);

[numthreads(8,8,1)]
void pose_quality(uint3 group : SV_GroupID, uint lane : SV_GroupIndex) {
    uint offset = 12 * (group.x * 64 + lane);
    uint3 job = landmarks.Load3(offset);
    uint vertex = mesh_buffers[NonUniformResourceIndex(job.x + 1)].Load(job.y);
    uint3 xyz = mesh_buffers[NonUniformResourceIndex(job.x + 2)].Load3(vertex * job.z);
    positions.Store3(offset, xyz);
}
