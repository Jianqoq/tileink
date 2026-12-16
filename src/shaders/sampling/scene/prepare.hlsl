ByteAddressBuffer packet : register(t0);
ByteAddressBuffer objects : register(t1);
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
}
