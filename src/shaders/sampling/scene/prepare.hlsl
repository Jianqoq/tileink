ByteAddressBuffer packet : register(t0);
ByteAddressBuffer objects : register(t1);
RWByteAddressBuffer output_records : register(u2);

#ifdef PARTITIONED
ByteAddressBuffer assignment : register(t3);
#endif

[numthreads(8,8,1)]
void scene_prepare(uint3 group : SV_GroupID, uint thread : SV_GroupIndex) {
    uint i = (group.x + 65535 * group.y) * 64 + thread;
    uint2 header = packet.Load2(0);
    if (i >= header.x) return;
    uint4 m = packet.Load4(16 + 16 * i);
    uint index = m.x & 0xffffff, mask = m.x >> 24;
    uint dst = header.y ? i * 104 : index * 64;
    uint src = 32 + 80 * index;
    [unroll] for (uint j=0; j<3; j++) {
        uint4 row = mask ? objects.Load4(src+16*j) : asuint(float4(j==0, j==1, j==2, 0));
        output_records.Store4(dst + 16*j, row);
    }
    uint flags = (m.y >> 31) << 3;
#ifdef PARTITIONED
        output_records.Store4(dst+48, 0);
        output_records.Store2(dst+64, 0);
        output_records.Store4(dst+72,uint4(index,mask,0,flags));
        output_records.Store4(dst+88,uint4(index,assignment.Load(index*4),m.zw));
#else
        output_records.Store4(dst+48,uint4(m.x,flags<<24,m.zw));
#endif
}
