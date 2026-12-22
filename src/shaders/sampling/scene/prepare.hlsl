ByteAddressBuffer packet : register(t0);
#ifdef TRANSFORMS_ONLY
RWByteAddressBuffer objects : register(u1);
#else
ByteAddressBuffer objects : register(t1);
#endif
#ifdef __spirv__
RWStructuredBuffer<uint2> output_records : register(u2);
#else
RWByteAddressBuffer output_records : register(u2);
#endif

#ifdef PARTITIONED
ByteAddressBuffer assignment : register(t3);
#endif

// TI_INSTANCE_WRITER
[numthreads(8,8,1)]
void scene_prepare(uint3 group : SV_GroupID, uint thread : SV_GroupIndex) {
    uint i=(group.x + 65535 * group.y) * 64 + thread;
    if (i>=packet.Load(0)) return;
#ifdef TRANSFORMS_ONLY
    // Slots are unique, in bounds and already initialized on both sides.
    // Preserve material data, opacity flags and the native BLAS address.
    uint src=16+52*i;
    uint slot=packet.Load(src);
    uint4 a=packet.Load4(src+4), b=packet.Load4(src+20), c=packet.Load4(src+36);
    uint dst=32+80*slot;
    objects.Store4(dst, a);
    objects.Store4(dst+16, b);
    objects.Store4(dst+32, c);
    objects.Store(dst+48, packet.Load(4));
    write_transform(64*slot, a, b, c);
#else
    uint4 meta=packet.Load4(16 + 16*i);
    uint slot=meta.x & 0xffffff;
#ifdef PARTITIONED
    bool partitioned=true;
    uint part=assignment.Load(slot*4);
#else
    bool partitioned=false;
    uint part=0;
#endif
    if ((meta.x>>24)==0) {
        write_spare(meta,partitioned,part,i);
        return;
    }
    uint src=32+80*slot;
    write_instance(meta,objects.Load4(src),objects.Load4(src+16),objects.Load4(src+32),
                   partitioned,part,i);
#endif
}
