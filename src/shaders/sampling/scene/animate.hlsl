ByteAddressBuffer config : register(t0);
#ifndef POSES_ONLY
Texture2D<float4> rows : register(t1);
#endif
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
#ifdef WORLD_STREAM
RWByteAddressBuffer world_positions : register(u8);
#endif
#ifdef DIRTY
Texture2D<float4> dirty : register(t7);
#endif
#ifdef HISTORY_GATE
groupshared uint edits;
#endif
// TI_INSTANCE_WRITER

// These values match Operation in animate.rs. Only a new Morton assignment needs a separate emission pass.
static const uint REBUILD=1, COMPACT=2, REGROUP=3, DENSE=4;

// Most transforms are well inside the safe range. Only extreme inputs
// need the full inverse check used by the host scene validator.
bool valid_affine(float4 a,float4 b,float4 d) {
    float3 x=cross(b.xyz,d.xyz);
    float det=dot(a.xyz,x);
    if(!all(isfinite(a)) || !all(isfinite(b)) || !all(isfinite(d)) || !isfinite(det) || det==0) return false;
    if(abs(det)>1e-8 && all(max(abs(a),max(abs(b),abs(d)))<1e8)) return true;
    float3 y=cross(d.xyz,a.xyz), z=cross(a.xyz,b.xyz);
    x/=det; y/=det; z/=det;
    return all(isfinite(x)) && all(isfinite(y)) && all(isfinite(z)) && all(isfinite(x*a.w+y*b.w+z*d.w));
}

void update_slot(uint3 group,uint thread) {
    uint i=(group.x+65535*group.y)*64+thread;
    uint4 c=config.Load4(0);
    uint mode=c.z;
#ifdef DIRTY
    uint dw,dh;
    dirty.GetDimensions(dw,dh);
    if(i>=dw*dh) return;
    float id=dirty.Load(int3(i%dw,i/dw,0)).x;
    if(!isfinite(id) || id<0 || id>=float(c.x) || id!=floor(id))return;
    i=uint(id);
    // Last word is independent of the history revision in .x. Only the
    // winning lane may access transform rows or append a native PTLAS record.
    uint stamp;
#ifdef __spirv__
    InterlockedExchange(table[5+5*i].w,c.w,stamp);
#else
    table.InterlockedExchange(92+80*i,c.w,stamp);
#endif
    if(stamp==c.w)return;
#endif
    if(i>=c.x) {
        if(mode==REBUILD && i<c.y) write_spare(packet.Load4(16+16*i),false,0,i);
        return;
    }
    uint base=32+80*i;
#ifndef DIRTY
    if(c.w==0) {
#ifdef __spirv__
        table[5+5*i].w=0;
#else
        table.Store(base+60,0);
#endif
    }
#endif
#ifdef POSES_ONLY
    if(mode==DENSE){
        // No amplification from reserved capacity. The current table holds
        // the last committed GPU transform, even after a streamed edit.
        write_instance(packet.Load4(16+16*i),read_row(base),read_row(base+16),
            read_row(base+32),true,assignment.Load(4*i),i);
        return;
    }
    const uint pose_offset=16;
    const bool moved=false;
#else
    uint w,h;
    rows.GetDimensions(w,h);
#ifdef WORLD_STREAM
    const uint planes=4, pose_offset=80;
#else
    const uint planes=3, pose_offset=16;
#endif
    int3 p=int3(i%w,i/w,0), step=int3(0,h/planes,0);
    float4 a=rows.Load(p), b=rows.Load(p+step), d=rows.Load(p+step*2);
    uint4 oldA=read_row(base),oldB=read_row(base+16),oldD=read_row(base+32);
#ifdef WORLD_STREAM
    float3 center=asfloat(config.Load3(16)), residual=asfloat(config.Load3(32));
    float3 high=float3(a.w,b.w,d.w), low=rows.Load(p+3*step).xyz;
    precise float3 position=(high-center)+(low-residual);
    a.w=position.x;b.w=position.y;d.w=position.z;
    bool valid=valid_affine(a,b,d);
    bool first=config.Load(28)!=0;
    uint address=24*i;
    if(valid || first){
        // On the first world submission the previous local rows were
        // authored relative to this cell. Seed even an invalid producer.
        if(!valid){
            // Tag untouched slots and keep the exact original local translation.
            high=asfloat(0x7fc00000u);
            low=asfloat(uint3(oldA.w,oldB.w,oldD.w));
        }
        world_positions.Store3(address,asuint(high));
        world_positions.Store3(address+12,asuint(low));
    }else{
        // Never accumulate rounded shifts from earlier, distant cells.
        high=asfloat(world_positions.Load3(address));
        low=asfloat(world_positions.Load3(address+12));
        precise float3 held=asuint(high.x)==0x7fc00000u
            ? (low+asfloat(config.Load3(48)))+asfloat(config.Load3(64)) : (high-center)+(low-residual);
        a=asfloat(oldA);b=asfloat(oldB);d=asfloat(oldD);
        a.w=held.x;b.w=held.y;d.w=held.z;
        valid=valid_affine(a,b,d);
    }
#else
    bool valid=valid_affine(a,b,d);
#endif
    // A translation built from a negative axis may contain signed zeros.
    // They do not change geometry or invalidate the endpoint distribution.
    bool moved=valid && !(all(asfloat(oldA)==a) && all(asfloat(oldB)==b) && all(asfloat(oldD)==d));
#endif
    bool posed=false;
    uint4 descriptor=read_row(base-16);
    if(asfloat(descriptor.w)<0){
        uint slot=uint(asfloat(descriptor.x));
        posed=config.Load(pose_offset+4*slot)!=0;
    }
    if(moved || posed) {
#ifndef POSES_ONLY
        mark(base+48,c.w);
#endif
#ifdef HISTORY_GATE
        // The prefix grows only on a selectable endpoint object.
        uint prior=0;
        if(i!=0)prior=read_row(base-96).z;
        InterlockedOr(edits,descriptor.z==prior?1u:2u);
#endif
#ifndef POSES_ONLY
        if(moved) {
            write_row(base,asuint(a));
            write_row(base+16,asuint(b));
            write_row(base+32,asuint(d));
        } else
#endif
        if(mode==0u) {
            // A pose refresh refits its BLAS in place. The ordinary TLAS
            // reads the unchanged address from the retained descriptor.
            // PTLAS still needs an explicit write to update its bounds.
            return;
        }
    } else if(mode!=REBUILD) return;

    if(mode==REGROUP) return;
    // No transform loads for pose-only refits on an ordinary TLAS.
#ifdef POSES_ONLY
    uint4 r0=read_row(base), r1=read_row(base+16), r2=read_row(base+32);
#else
    // Invalid matrices retain the last good rows, including on a rebuild.
    uint4 r0=moved?asuint(a):oldA, r1=moved?asuint(b):oldB, r2=moved?asuint(d):oldD;
#endif
    uint4 meta=packet.Load4(16+16*i);
    uint part=0, record=i;
    if(mode==COMPACT) {
        part=assignment.Load(4*i);
        // Reserve one contiguous range per live subgroup. Use the active
        // mask here, after dirty-slot validation, not a fixed wave width.
        uint count=WaveActiveCountBits(true);
        uint start=0;
        if(WaveIsFirstLane()){
#ifdef __spirv__
            InterlockedAdd(output_records[1].y,count,start);
            if(start==0)output_records[0].x=1;
#else
            output_records.InterlockedAdd(12,count,start);
            if(start==0)output_records.Store(0,1);
#endif
        }
        record=WaveReadLaneFirst(start)+WavePrefixCountBits(true);
    }
    write_instance(meta,r0,r1,r2,mode==COMPACT,part,record);
}

[numthreads(8,8,1)]
void animate(uint3 group : SV_GroupID, uint thread : SV_GroupIndex) {
#ifdef HISTORY_GATE
    if(thread==0)edits=0;
    GroupMemoryBarrierWithGroupSync();
#endif
    update_slot(group,thread);
#ifdef HISTORY_GATE
    GroupMemoryBarrierWithGroupSync();
    if(thread==0 && edits!=0){
#ifdef __spirv__
        InterlockedOr(table[0].w,edits);
#else
        table.InterlockedOr(12,edits);
#endif
    }
#endif
}
