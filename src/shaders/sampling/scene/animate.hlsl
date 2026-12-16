ByteAddressBuffer config : register(t0);
Texture2D<float4> rows : register(t1);
#ifdef __spirv__
// The object table consists of aligned 16-byte rows. Preserve vector
// loads and stores in SPIR-V. D3D12 binds the buffer as a raw UAV.
RWStructuredBuffer<uint4> table : register(u2);
uint4 read_row(uint offset) { return table[offset/16]; }
void write_row(uint offset, uint4 row) { table[offset/16]=row; }
void mark(uint offset, uint revision) { table[offset/16].x=revision; }
#else
RWByteAddressBuffer table : register(u2);
uint4 read_row(uint offset) { return table.Load4(offset); }
void write_row(uint offset, uint4 row) { table.Store4(offset,row); }
void mark(uint offset, uint revision) { table.Store(offset,revision); }
#endif
ByteAddressBuffer packet : register(t3);
ByteAddressBuffer assignment : register(t4);
#ifdef __spirv__
// PTLAS records stride by 104 bytes, so even the odd records are 8-byte aligned.
RWStructuredBuffer<uint2> output_records : register(u5);
#else
RWByteAddressBuffer output_records : register(u5);
#endif
#ifdef METRICS
RWByteAddressBuffer metrics : register(u6);
groupshared uint changed, farMoves, occupied;
#endif
// TI_INSTANCE_WRITER

// Match the four modes in Stream. Reuse the same pipeline on a layout
// change. Only a new Morton assignment needs a separate emission pass.
static const uint REBUILD=1, COMPACT=2, REGROUP=3;

void update_slot(uint3 group,uint thread) {
    uint i=(group.x+65535*group.y)*64+thread;
    uint4 c=config.Load4(0);
    uint mode=c.z;
    if(i>=c.x) {
        if(mode==REBUILD && i<c.y) write_spare(packet.Load4(16+16*i),false,0,i);
        return;
    }
    uint base=32+80*i;
    uint w,h;
    rows.GetDimensions(w,h);
    int3 p=int3(i%w,i/w,0), step=int3(0,h/3,0);
    float4 a=rows.Load(p), b=rows.Load(p+step), d=rows.Load(p+step*2);
    uint4 oldA=read_row(base),oldB=read_row(base+16),oldD=read_row(base+32);
    float det=dot(a.xyz,cross(b.xyz,d.xyz));
    bool valid=all(isfinite(a)) && all(isfinite(b)) && all(isfinite(d)) && isfinite(det) && det!=0;
    bool moved=valid && !(all(oldA==asuint(a)) && all(oldB==asuint(b)) && all(oldD==asuint(d)));
    bool posed=false;
    uint4 descriptor=read_row(base-16);
    if(asfloat(descriptor.w)<0){
        uint slot=uint(asfloat(descriptor.x));
        posed=config.Load(16+4*slot)!=0;
    }
    // Invalid matrices retain the last good rows, even after a layout switch.
    uint4 r0=moved?asuint(a):oldA, r1=moved?asuint(b):oldB, r2=moved?asuint(d):oldD;
    if(moved || posed) {
        mark(base+48,c.w);
#ifdef METRICS
        float3 prev=asfloat(uint3(oldA.w,oldB.w,oldD.w));
        // Count each instance once, even when pose and transform both changed.
        float3 t=moved?float3(a.w,b.w,d.w):prev;
        float span=valid?max(max(length(a.xyz),length(b.xyz)),max(length(d.xyz),1e-6f)):1;
        uint3 cell=asuint(int3(clamp(floor(t/(span*8)),-2.0e9,2.0e9)));
        uint bin=(cell.x*73856093u ^ cell.y*19349663u ^ cell.z*83492791u)&31;
        InterlockedAdd(changed,1);
        if(distance(t,prev)>span*4)InterlockedAdd(farMoves,1);
        InterlockedOr(occupied,1u<<bin);
#endif
        if(moved) {
            write_row(base,r0);
            write_row(base+16,r1);
            write_row(base+32,r2);
        }
    } else if(mode!=REBUILD) return;

    if(mode==REGROUP) return;
    uint4 meta=packet.Load4(16+16*i);
    uint part=0, record=i;
    if(mode==COMPACT) {
        part=assignment.Load(4*i);
#ifdef __spirv__
        InterlockedAdd(output_records[1].y,1,record);
        if(record==0)output_records[0].x=1;
#else
        output_records.InterlockedAdd(12,1,record);
        if(record==0)output_records.Store(0,1);
#endif
    }
    write_instance(meta,r0,r1,r2,mode==COMPACT,part,record);
}

[numthreads(8,8,1)]
void animate(uint3 group : SV_GroupID, uint thread : SV_GroupIndex) {
#ifdef METRICS
    if(thread==0){changed=0;farMoves=0;occupied=0;}
    GroupMemoryBarrierWithGroupSync();
#endif
    update_slot(group,thread);
#ifdef METRICS
    GroupMemoryBarrierWithGroupSync();
    if(thread==0 && changed!=0) {
        metrics.InterlockedAdd(0,changed);
        metrics.InterlockedAdd(4,farMoves);
        metrics.InterlockedOr(8,occupied);
    }
#endif
}
