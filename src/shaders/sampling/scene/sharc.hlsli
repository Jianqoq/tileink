// A four-way world-space hash. Keys live across frames. The resolve pass
// is the sole writer of history and the sole owner of eviction.
struct TiSharcSeed {
    uint address;
    float3 prefix, throughput;
};

// Keep the grid anchored to world axes. Camera motion only changes which
// octave is selected, never the meaning of an existing key.
float ti_sharc_side(float3 position){
    float3 delta=position-asfloat(TI_RAW(2)).xyz;
    float d2=dot(delta,delta);
    return (1.0f/32.0f)*exp2(min(20.0f,floor(log2(max(1.0f,d2/16.0f))*0.5f)));
}

uint ti_sharc_find(float3 position,float3 normal,uint material,float3 albedo,float side){
    float3 voxel=floor(position/side);
    if(!all(abs(voxel)<2147483648.0f))return ~0u;
    uint3 cell=asuint(int3(voxel));
    uint3 n=uint3(round(saturate(normal*0.5f+0.5f)*4.0f));
    // A material can cover a whole atlas. Keep distinct base colours apart.
    uint3 c=uint3(round(sqrt(saturate(albedo))*4.0f));
    uint features=n.x+5u*(n.y+5u*(n.z+5u*(c.x+5u*(c.y+5u*c.z))));
    uint surface=ti_pcg(material)^ti_pcg(features^asuint(side));
    uint bucket=ti_pcg(surface+cell.x*11279987u+cell.y*50331653u+cell.z*20000003u);
    uint tag=ti_pcg(surface^(cell.x*2796413u)^(cell.y*741101u)^(cell.z*174763u))|1u;
    uint base=(bucket&(TI_RAW(18).z-1u)&~3u)*TI_SHARC_BYTES;
#if TI_ORCA
    base+=24u*TI_RAW(18).z;
#endif
    // A previous key can live beyond a newly evicted slot. Search the
    // entire bucket before claiming empty storage. Competing seed threads
    // try slots in the same order, with an atomic claim for every write.
    uint empty=0u;
    [unroll]for(uint i=0;i<4u;++i){
        uint address=base+i*TI_SHARC_BYTES;
        uint key=frame_grid.Load(address);
        if(key==tag)return address;
        if(key==0u)empty|=1u<<i;
    }
#if TI_FRAME_SEED
        [loop]while(empty!=0u){
            uint address=base+firstbitlow(empty)*TI_SHARC_BYTES;
            uint occupied;
            frame_grid.InterlockedCompareExchange(address,0u,tag,occupied);
            if(occupied==0u || occupied==tag)return address;
            empty&=empty-1u;
        }
#endif
    return ~0u;
}

#if TI_FRAME_SEED
// Prefix includes emission at this vertex. The cell stores only the
// remaining outgoing light, independent of how this path reached it.
void ti_sharc_accumulate(TiSharcSeed seed,float3 radiance){
    float3 suffix=(radiance-seed.prefix)/seed.throughput;
    uint a=seed.address;
    if(!all(isfinite(suffix)) || any(suffix<0) || any(suffix>=65536.0f)){
        frame_grid.InterlockedOr(a+20u,1u);
        return;
    }
    uint3 add=uint3(round(suffix*65536.0f)),previous;
    frame_grid.InterlockedAdd(a+4u,add.x,previous.x);
    frame_grid.InterlockedAdd(a+8u,add.y,previous.y);
    frame_grid.InterlockedAdd(a+12u,add.z,previous.z);
    frame_grid.InterlockedAdd(a+16u,1u);
    if(any(previous>~add))frame_grid.InterlockedOr(a+20u,1u);
}
#else
bool ti_sharc_lookup(uint address,out float3 suffix){
    suffix=0;
    if(address==~0u)return false;
    uint4 history=frame_grid.Load4(address+24u);
    if((history.w&65535u)<4u)return false;
    suffix=asfloat(history.xyz);
    return true;
}
#endif
