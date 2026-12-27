// Gather from the original index prefix or from a precomputed list of unique
// vertex IDs after it. Shading and motion use the original mesh and face IDs.
ByteAddressBuffer mesh_buffers[TI_MESH_SLOTS] : register(t30);
ByteAddressBuffer info : register(t0);
RWByteAddressBuffer positions : register(u1);
#if TI_POSE_TEXTURE
Texture2D<float4> pose_atlas : register(t2);
#endif

uint3 read_position(uint4 cfg, uint index) {
    uint vertex = mesh_buffers[cfg.x + 1].Load(4 * index);
#if TI_POSE_TEXTURE
    return asuint(pose_atlas.Load(int3((vertex & 255u) * (cfg.z / 16), vertex >> 8, 0)).xyz);
#elif TI_POSE_BUFFER
    return mesh_buffers[cfg.x + 2].Load3(cfg.z * vertex);
#else
    return mesh_buffers[cfg.x].Load3(cfg.z * vertex);
#endif
}

#if TI_CLUSTER_ANIMATION
groupshared uint changed;

// Native GPU addresses. Keep high words and carry across a 4 GiB boundary.
uint2 address_at(uint offset, uint index, uint stride) {
    uint2 base = info.Load2(offset);
    uint a = index & 65535, b = index >> 16;
    uint c = stride & 65535, d = stride >> 16;
    uint lo = index * stride;
    uint mid = b * c + ((a * c) >> 16);
    uint hi = b * d + (mid >> 16) + (((mid & 65535) + a * d) >> 16);
    lo += base.x;
    return uint2(lo, base.y + hi + uint(lo < base.x));
}
#endif

[numthreads(8,8,1)]
void cluster_vertices(uint3 group : SV_GroupID, uint lane : SV_GroupIndex) {
    uint id = group.x + 65535 * group.y;
#if TI_CLUSTER_ANIMATION
    uint4 cfg = info.Load4(0);
    uint3 ranges = info.Load3(20);
    if (id >= ranges.z) return;
    uint start = id * ranges.y;
    uint count = min(cfg.y - start, ranges.y);
    if (ranges.x != 0) {
        uint2 span = mesh_buffers[cfg.x + 1].Load2(4 * (ranges.x + 2 * id));
        start = span.x;
        count = span.y;
    }
    uint4 packet = info.Load4(32);
    bool first = packet.w != 0;
    if (lane == 0) changed = 0;
    GroupMemoryBarrierWithGroupSync();
    bool dirty = first;
    for (uint j = lane; j < count; j += 64) {
        uint at = (start + j) * 12;
        uint3 xyz = read_position(cfg, info.Load(16) + start + j);
        if (!first) dirty |= any(positions.Load3(at) != xyz);
        positions.Store3(at, xyz);
    }
    if (dirty) InterlockedOr(changed, 1);
    GroupMemoryBarrierWithGroupSync();
    if (lane != 0 || changed == 0) return;

    // Explicit destinations let the dirty list be in any order. The BLAS
    // consumes the full immutable address list, including unchanged clusters.
    uint slot = id;
    if (first) {
        if (id == 0) positions.Store2(packet.z, uint2(ranges.z, 1));
    } else {
        positions.InterlockedAdd(packet.z, 1, slot);
        if (slot == 0) positions.Store(packet.z + 4, 1);
    }
    uint2 strides = info.Load2(72);
    positions.Store2(packet.x + slot * 8, address_at(56, id, strides.x));
#if TI_CLUSTER_DIRECT
    uint src = info.Load(80) + id * 64;
    uint arg = packet.y + slot * 64;
    [unroll] for (uint k = 0; k < 64; k += 16)
        positions.Store4(arg + k, positions.Load4(src + k));
#else
    uint arg = packet.y + slot * 32;
    positions.Store4(arg, uint4(0, 0, address_at(64, id, strides.y)));
    positions.Store4(arg + 16, uint4(address_at(48, start, 12), 12, 0));
#endif
#else
    // StaticGathers binds the geometry table once for all rigid pages.
    if (id >= info.Load(0)) return;
    uint record = info.Load(4 + 4 * id);
    uint4 cfg = info.Load4(record);
    uint2 base = info.Load2(record + 16);
    uint corner = (id - base.y) * 64 + lane;
    if (corner >= cfg.y) return;
    positions.Store3(cfg.w + 12 * corner, read_position(cfg, base.x + corner));
#endif
}
