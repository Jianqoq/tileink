// Each pixel may append once to each of two lists. A wave reserves a
// contiguous span even when only a few of its lanes will trace a ray.
#define HY_PIXEL_MASK 0x1fffffffu
#define HY_SPEC 0x40000000u
// The low 29 bits are the pixel index. Tag a stochastically continued
// sheet so the walker compensates only after shading that interface.
#define HY_SAMPLED_SHEET 0x20000000u
#define HY_SHEET_PERIOD 8u
#define HY_GLASS 0x80000000u
#define HY_DEBUG_SOURCE (TI_RAW(0u).z==15u)

#if HY_DEFER_MATTE || HY_FINISH_MATTE || HY_DEFER_REAR_MATTE || HY_FINISH_REAR_MATTE
#define HY_MATTE_BASE (HY_IR_BASE+HY_REUSE_SLOTS*HY_IR_STRIDE+36u)
#define HY_MATTE_BYTES 112u
#define HY_MATTE_CAPACITY TI_RAW(5u).x
// The rear receiver list is filled from its back. Its front counter is free.
#define HY_MATTE_COUNT 0u
#endif

#if HY_DEFER_MATTE || HY_DEFER_REAR_MATTE
uint hy_reserve_matte() {
#if defined(__spirv__)
    // Do not rely on subgroup reconvergence under divergent control flow.
    uint index;
    next_queue.InterlockedAdd(HY_MATTE_COUNT,1u,index);
    return index;
#else
    uint count=WaveActiveCountBits(true),rank=WavePrefixCountBits(true),start=0;
    if(WaveIsFirstLane())next_queue.InterlockedAdd(HY_MATTE_COUNT,count,start);
    return WaveReadLaneFirst(start)+rank;
#endif
}
#endif

uint2 hy_coord(uint id) {
    return uint2(id%HY_SIZE.x,id/HY_SIZE.x);
}

// For complete groups the dispatch reads consecutive queue entries. Odd
// tails use a plain linear index, with no padding between launches.
uint hy_task_index(uint2 p){
    if(any((HY_SIZE&7u)!=0u))return p.x+p.y*HY_SIZE.x;
    return (p.y&~7u)*HY_SIZE.x+((p.x&~7u)<<3u)+(p.y&7u)*8u+(p.x&7u);
}
// Odd tails contain only one possible row or column.
#if HY_AMBIENT
uint2 hy_reflection_anchor(uint2 p) {
    uint2 tile=p>>1u;
    uint phase=hy_hash(HY_FRAME^hy_hash(tile.x+tile.y*HY_SIZE.x))&3u;
    return (tile<<1u)+uint2(phase&1u,phase>>1u)*uint2((tile<<1u)+1u<HY_SIZE);
}
#endif

// The first N words belong to transmission receivers, the next N to optics. Producers
// append once per pixel per queue. Opposite ends have independent counters
// and no padding, so they cannot overlap even at full occupancy.
#if HY_AMBIENT
void hy_enqueue_pair(uint counter,uint start,uint task,bool back) {
    uint count=WaveActiveCountBits(back);
    uint rank=WavePrefixCountBits(back);
    uint frontCount=WaveActiveCountBits(true)-count;
    uint frontRank=WavePrefixCountBits(true)-rank;
    uint left=0,right=0;
    if(WaveIsFirstLane()){
        if(frontCount>0u)next_queue.InterlockedAdd(counter,frontCount,left);
        if(count>0u)next_queue.InterlockedAdd(counter+4u,count,right);
    }
    uint front=WaveReadLaneFirst(left)+frontRank;
    uint tail=HY_SIZE.x*HY_SIZE.y-1u-WaveReadLaneFirst(right)-rank;
    next_queue.Store(16u+4u*(start+(back?tail:front)),task);
}
void hy_enqueue_transmission_receiver(uint task) {
    hy_enqueue_pair(0u,0u,task,true);
}
void hy_enqueue_optics(uint task) {
    hy_enqueue_pair(8u,HY_SIZE.x*HY_SIZE.y,task,TI_RAW(21u).w==2u && (task&HY_GLASS)!=0u);
}
#endif
#if HY_REFLECT_FIRST || HY_CONTINUE
// Before reflection, the back entries fit entirely above the front
// entries. A reflection can spawn a continuation while other waves still
// read the front. Put any overlapping tail in the now idle transmission receiver queue.
// The front count no longer changes, so both passes use the same mapping.
uint hy_continuation_index(uint rank) {
    uint n=HY_SIZE.x*HY_SIZE.y;
    uint i=n-1u-rank;
    return i<next_queue.Load(8u)?i:n+i;
}
#endif
#if HY_REFLECT_FIRST
void hy_resume(uint task) {
    uint total=WaveActiveCountBits(true);
    uint rank=WavePrefixCountBits(true);
    uint first=0;
    if(WaveIsFirstLane())next_queue.InterlockedAdd(12u,total,first);
    uint count=WaveReadLaneFirst(first)+rank;
    uint index=hy_continuation_index(count);
    next_queue.Store(16u+4u*index,task);
}
#endif
#if HY_REAR_TRANSMISSION || HY_OPTICS
float4 hy_reflected(float3 rgb,float distance,float source) {
    return float4(HY_DEBUG_SOURCE?float3(source==2,source==1,source==3):rgb,distance);
}
#endif
