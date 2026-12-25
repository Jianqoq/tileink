// The resolve pass supplies its own dimensions and byte offset.
#ifndef TI_SHARC_SLOTS
#define TI_SHARC_SLOTS (TI_RAW(18).z)
#if TI_ORCA
#define TI_SHARC_BASE (24u*TI_SHARC_SLOTS)
#else
#define TI_SHARC_BASE 0u
#endif
#endif

// The cache has separate key, atomic sum and resolved planes. A combined
// cache places all three after ORCA. Indices, unlike offsets, fit in 22 bits.
uint ti_rc_sum(uint id){return TI_SHARC_BASE+8u*TI_SHARC_SLOTS+16u*id;}
uint ti_rc_history(uint id){return TI_SHARC_BASE+24u*TI_SHARC_SLOTS+16u*id;}

// One slot is reserved for update-path metering. Its history plane holds
// last frame's limit, a fixed-point log sum, a count and an overflow flag.
// Keeping these after the ORCA planes also preserves the allocation limit.
uint ti_rc_meter(){return ti_rc_history(TI_SHARC_SLOTS-1u);}
float ti_rc_side(uint level){return exp2(float(level)-6.0f);}

// Two independently claimable, nonzero words avoid 64-bit atomics.
// XYZ use 17 signed bits each, normal octant 3 and level 8. Never wrap
// an out-of-range coordinate onto a different part of a large world.
uint2 ti_rc_key(int3 cell,uint level,uint octant){
    if(any(cell < -65536)||any(cell>65535))return 0;
    uint3 v=asuint(cell)&131071u;
    return uint2(v.x|((v.y&16383u)<<17),(v.y>>14)|(v.z<<3)|(level<<20)|(octant<<28))|0x80000000u;
}
uint ti_rc_start(uint2 key){
    uint h=key.x*0x9e3779b1u+key.y*0x85ebca77u;
    h^=h>>16;h*=0x7feb352du;h^=h>>15;
    // Layout guarantees at least eight entries and a power of two.
    return h&(TI_SHARC_SLOTS-8u);
}

// One aligned 64-byte bucket. A full bucket falls back to tracing.
uint ti_rc_probe(uint start,uint2 key,out uint available){
    uint match=0u;
    available=0u;
    [unroll]for(uint j=0u;j<4u;j++){
        uint4 words=frame_grid.Load4(TI_SHARC_BASE+8u*start+16u*j);
        uint bits=1u<<(j*2u);
        if(all(words.xy==key))match|=bits;
        if(all(words.zw==key))match|=bits*2u;
        if(!words.x||(words.x==key.x&&!words.y))available|=bits;
        if(!words.z||(words.z==key.x&&!words.w))available|=bits*2u;
    }
    if(start+8u==TI_SHARC_SLOTS)available&=127u;
    return match==0u?~0u:start+firstbitlow(match);
}

uint ti_rc_find(uint2 key){
    if(!key.x)return ~0u;
    uint unused;
    return ti_rc_probe(ti_rc_start(key),key,unused);
}

float4 ti_rc_unpack(uint2 words){
    return f16tof32(uint4(words.x,words.x>>16u,words.y,words.y>>16u)&65535u);
}
uint2 ti_rc_pack(float4 rgbn){
    uint4 h=f32tof16(clamp(rgbn,0.0f,65504.0f));
    return h.xz|(h.yw<<16u);
}
