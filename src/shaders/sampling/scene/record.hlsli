void store_pair(uint addr,uint2 v) {
#ifdef __spirv__
    output_records[addr/8]=v;
#else
    output_records.Store2(addr,v);
#endif
}
void store_record_row(uint addr,uint4 v) {
#ifdef __spirv__
    store_pair(addr,v.xy);
    store_pair(addr+8,v.zw);
#else
    output_records.Store4(addr,v);
#endif
}
void write_transform(uint addr, uint4 a, uint4 b, uint4 d) {
    store_record_row(addr, a);
    store_record_row(addr+16, b);
    store_record_row(addr+32, d);
}
// Both host edits and resident updates produce the same native ABI.
// Each full TLAS slot is 64 bytes, each PTLAS WRITE_INSTANCE is 104 bytes.
void write_instance(uint4 meta, uint4 a, uint4 b, uint4 d,
                    bool partitioned, uint partition, uint record) {
    uint slot=meta.x & 0xffffff, mask=meta.x >> 24;
    // Opaque compound BLASes share a compact, one-based record address.
    // The logical instance ID still selects the transform and hit attributes.
    bool packed=meta.y!=0u && (meta.y>>31)==0u;
    // 10: force an alpha test. 11: the attached four-state micromap
    // determines opacity, with unknown cells still tested in the shader.
    uint flags=uint((meta.y>>30u)==2u)<<3u;
    // Inline DXR queries do not dispatch a hit group. Keep the instance ID
    // intact and carry the cutout UV bits in the hit group contribution.
#ifdef __spirv__
    const uint corners=0u;
#else
    uint corners=packed ? 0u : meta.y&0xffffffu;
#endif
    uint addr=partitioned ? 32+104*record : (packed ? meta.y-1u : slot)*64;
    write_transform(addr, a, b, d);
    if(partitioned) {
        store_record_row(addr+48, 0);
        store_pair(addr+64, 0);
        store_record_row(addr+72, uint4(slot,mask,corners,flags));
        store_record_row(addr+88, uint4(slot,partition,meta.zw));
    } else {
        store_record_row(addr+48, uint4(meta.x,(flags<<24)|corners,meta.zw));
    }
}
void write_spare(uint4 meta, bool partitioned, uint partition, uint record) {
    write_instance(meta,asuint(float4(1,0,0,0)),asuint(float4(0,1,0,0)),
                   asuint(float4(0,0,1,0)),partitioned,partition,record);
}
