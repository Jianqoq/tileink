// Each pixel may append once to each of two lists. A wave reserves a
// contiguous span even when only a few of its lanes will trace a ray.
#define HY_PIXEL_MASK 0x1fffffffu
#define HY_JOINT 0x80000000u
#define HY_SPEC 0x40000000u
// The low 29 bits are the pixel index. Tag a stochastically continued
// sheet so the walker compensates only after shading that interface.
#define HY_SAMPLED_SHEET 0x20000000u
#define HY_SHEET_PERIOD 8u
#define HY_GLASS 0x80000000u
#define HY_DEBUG_SOURCE (TI_RAW(0u).z==15u)

uint2 hy_coord(uint id) {
    return uint2(id%HY_SIZE.x,id/HY_SIZE.x);
}

// For complete groups the dispatch reads consecutive queue entries. Odd
// tails use a plain linear index, with no padding between launches.
uint hy_task_index(uint2 p){
    if(any((HY_SIZE&7u)!=0u))return p.x+p.y*HY_SIZE.x;
    return (p.y&~7u)*HY_SIZE.x+((p.x&~7u)<<3u)+(p.y&7u)*8u+(p.x&7u);
}
#if HY_AMBIENT || HY_PROBE || HY_MERGE || HY_GATHER
// Snap cells within arithmetic roundoff of a boundary before computing
// both the key and interpolation weights. A true fraction stays fractional.
float3 hy_lattice(float3 world,float pitch){
    float3 v=world/pitch;
    float3 r=round(v);
    float3 e=min(0.0005f.xxx,9.536743e-7f*max(1,abs(v)));
    return lerp(v,r,float3(abs(v-r)<=e));
}
// Compare actual cells, not just hashes. Quantized surface orientation
// and local plane offset keep opposing faces of thin walls apart.
uint4 hy_key(int3 cell, int3 q, int plane) {
    uint code=uint(q.x+8)|(uint(q.y+8)<<5)|(uint(q.z+8)<<10)|(uint(plane+64)<<15);
    return uint4(asuint(cell),code);
}
uint4 hy_home(float3 position,int3 q,float pitch) {
    float3 x=hy_lattice(position,pitch);
    int plane=int(round(dot(frac(x),float3(q))*2));
    return hy_key(int3(floor(x)),q,plane);
}
uint4 hy_home(uint2 p,float pitch) {
    int3 q=int3(round(TI_LOAD(gbuf,p).xyz*8));
    return hy_home(TI_LOAD(receivers,hy_plane(p,3u)).xyz,q,pitch);
}
#if HY_SCREEN_PROBES
// Each half of a 4x4 tile retains one independent trace, rotating through
// its eight pixels over eight frames. Ambient stores this tag in its fourth component.
#define HY_INTERVAL_ONLY_TAG 5u
uint2 hy_screen_probe_origin(uint2 p,uint i) {
    uint2 tile=p>>2u;
    uint phase=(HY_FRAME+hy_hash(tile.x+tile.y*((HY_SIZE.x+3u)>>2u)))&7u;
    uint lane=i==0u?phase:((phase*5u+3u)&7u);
    return 4u*tile+uint2(2u*i+(lane&1u),lane>>1u);
}
#endif
// Odd tails contain only one possible row or column.
uint2 hy_probe_anchor(uint2 p) {
    uint2 tile=p>>1u;
    uint phase=hy_hash(HY_FRAME^hy_hash(tile.x+tile.y*HY_SIZE.x))&3u;
    return (tile<<1u)+uint2(phase&1u,phase>>1u)*uint2((tile<<1u)+1u<HY_SIZE);
}
#endif

// The first N words belong to probes, the next N to optics. Producers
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
void hy_enqueue_probe(uint task,bool diffuse) {
#if HY_GROUPED_FRONT
    if(diffuse){
        // Keep ordinary and joint work in separate contiguous spans.
        // Each receiver still contributes at most one word (D94).
        bool joint=(task&HY_JOINT)!=0u;
        uint rightCount=WaveActiveCountBits(joint);
        uint leftCount=WaveActiveCountBits(true)-rightCount;
        uint rightRank=WavePrefixCountBits(joint);
        uint leftRank=WavePrefixCountBits(true)-rightRank;
        uint left=0,right=0;
        if(WaveIsFirstLane()){
            if(leftCount>0u)hy_front_queue.InterlockedAdd(0u,leftCount,left);
            if(rightCount>0u)hy_front_queue.InterlockedAdd(4u,rightCount,right);
        }
        uint front=WaveReadLaneFirst(left)+leftRank;
        uint tail=HY_SIZE.x*HY_SIZE.y-1u-WaveReadLaneFirst(right)-rightRank;
        hy_front_queue.Store(16u+4u*(joint?tail:front),task);
        return;
    }
#endif
    hy_enqueue_pair(0u,0u,task,!diffuse);
}
void hy_enqueue_optics(uint task) {
    hy_enqueue_pair(8u,HY_SIZE.x*HY_SIZE.y,task,TI_RAW(21u).w==2u && (task&HY_GLASS)!=0u);
}
#endif
#if HY_REFLECT_FIRST || HY_CONTINUE
// Before reflection, the back entries fit entirely above the front
// entries. A reflection can spawn a continuation while other waves still
// read the front. Put any overlapping tail in the now idle probe queue.
// The front count no longer changes, so both passes use the same mapping.
uint hy_continuation_index(uint rank) {
    uint n=HY_SIZE.x*HY_SIZE.y;
    uint i=n-1u-rank;
    return i<next_queue.Load(8u)?i:n+i;
}
#endif
#if HY_PROBE || HY_REFLECT_FIRST
// A joint probe has no primary optical item. Send it directly to the
// walker in a split dispatch. Unified dispatch consumes the front only.
void hy_resume(uint task) {
    uint total=WaveActiveCountBits(true);
    uint rank=WavePrefixCountBits(true);
    uint first=0;
#if HY_REFLECT_FIRST
    const bool back=true;
#else
    bool back=TI_RAW(21u).w==2u;
#endif
    if(WaveIsFirstLane())next_queue.InterlockedAdd(back?12u:8u,total,first);
    uint count=WaveReadLaneFirst(first)+rank;
#if HY_REFLECT_FIRST
    uint index=hy_continuation_index(count);
#else
    uint n=HY_SIZE.x*HY_SIZE.y;
    uint index=back?2u*n-1u-count:n+count;
#endif
    next_queue.Store(16u+4u*index,task);
}
#endif
#if HY_PROBE || HY_OPTICS
float4 hy_reflected(float3 rgb,float distance,float source) {
    return float4(HY_DEBUG_SOURCE?float3(source==2,source==1,source==3):rgb,distance);
}
#endif
