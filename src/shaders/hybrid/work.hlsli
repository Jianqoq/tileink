// Each pixel may append once to each of two lists. A wave reserves a
// contiguous span even when only a few of its lanes will trace a ray.
#define HY_PIXEL_MASK 0x1fffffffu
#define HY_JOINT 0x80000000u
#define HY_SPEC 0x40000000u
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
uint4 hy_home(uint2 p,float pitch) {
    int3 q=int3(round(TI_LOAD(gbuf,p).xyz*8));
    float3 x=hy_lattice(TI_LOAD(receivers,hy_plane(p,3u)).xyz,pitch);
    int plane=int(round(dot(frac(x),float3(q))*2));
    return hy_key(int3(floor(x)),q,plane);
}
// Odd tails contain only one possible row or column.
uint2 hy_probe_anchor(uint2 p) {
    uint2 tile=p>>1u;
    uint phase=hy_hash(HY_FRAME^hy_hash(tile.x+tile.y*HY_SIZE.x))&3u;
    return (tile<<1u)+uint2(phase&1u,phase>>1u)*uint2((tile<<1u)+1u<HY_SIZE);
}
#endif

#if HY_AMBIENT
// Long probe paths grow from the front, single-hit probes from the back.
// A 1/8 continuation is compensated by 8 at the next diffuse vertex.
void hy_enqueue_probe(uint task,bool extra) {
    uint count=WaveActiveCountBits(extra);
    uint rank=WavePrefixCountBits(extra);
    uint otherCount=WaveActiveCountBits(true)-count;
    uint otherRank=WavePrefixCountBits(true)-rank;
    uint left=0,right=0;
    if(WaveIsFirstLane()){
        if(count>0u)next_queue.InterlockedAdd(0u,count,left);
        if(otherCount>0u)next_queue.InterlockedAdd(4u,otherCount,right);
    }
    uint front=WaveReadLaneFirst(left)+rank;
    uint back=HY_SIZE.x*HY_SIZE.y-1u-WaveReadLaneFirst(right)-otherRank;
    next_queue.Store(16u+4u*(extra?front:back),task);
}
#endif

#if HY_AMBIENT || HY_PROBE
// A joint sample is issued here by the probe stage only if it still
// needs the optical integrator. It never appears in both producers.
void hy_enqueue_optics(uint task) {
    uint total=WaveActiveCountBits(true);
    uint rank=WavePrefixCountBits(true);
    uint first=0;
    if(WaveIsFirstLane())next_queue.InterlockedAdd(8u,total,first);
    uint index=HY_SIZE.x*HY_SIZE.y+WaveReadLaneFirst(first)+rank;
    next_queue.Store(16u+4u*index,task);
}
#endif
#if HY_PROBE || HY_OPTICS
#if HY_REFLECT_FIRST
// The probe dispatch has finished reading the first N words. The reflection
// pass reads only the second half and pushes at most one item per pixel
// into the now free first half. The fourth counter is reset with the others.
void hy_defer(uint item) {
    uint total=WaveActiveCountBits(true);
    uint rank=WavePrefixCountBits(true);
    uint first=0u;
    if(WaveIsFirstLane())next_queue.InterlockedAdd(12u,total,first);
    next_queue.Store(16u+4u*(WaveReadLaneFirst(first)+rank),item);
}
#endif
float4 hy_reflected(float3 rgb,float distance,float source) {
    return float4(HY_DEBUG_SOURCE?float3(source==2,source==1,source==3):rgb,distance);
}
#endif
