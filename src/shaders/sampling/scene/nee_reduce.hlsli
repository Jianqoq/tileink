// The path queue is finished. Its two scratch words per pixel can now
// hold a half-resolution proposal without allocating another texture.
RWByteAddressBuffer records:register(u1);
uint2 ti_at_bound(int2 q){return uint2(clamp(q,0,int2(extent)-1));}
uint2 ti_at_read(int2 q){return records.Load2(ti_at_pixel(ti_at_bound(q))+8u);}
uint ti_at_global(uint h){
    uint n=records.Load(ti_at_counts());
    uint proxy=records.Load(ti_at_proxies()+4u*(ti_at_hash(h)%n));
    return 1u+ti_at_first(proxy&TI_AT_RUN_MASK);
}
// Each 4x4 window advances by two pixels. Read the shared footprint once,
// including its clamped one-pixel border. All lanes must reach the barrier.
groupshared uint2 patchVotes[18*18];
[numthreads(8,8,1)]
void nee_neighborhood(uint2 cell:SV_DispatchThreadID,uint lane:SV_GroupIndex,
                      uint2 local:SV_GroupThreadID,uint2 g:SV_GroupID){
    int2 first=int2(g*16u)-1;
    [unroll]for(uint i=0u;i<6u;i++){
        uint j=lane+64u*i;
        if(j<324u)patchVotes[j]=ti_at_read(first+int2(j%18u,j/18u));
    }
    GroupMemoryBarrierWithGroupSync();
    uint patchIndex=local.y*36u+local.x*2u;
    uint2 origin=cell*2u;
    if(any(origin>=extent))return;
#if TI_AT_STRIPED_VOTES
    if(cell.x<TI_AT_VOTE_STRIPES/2u && cell.y<=lights)
        records.Store2(ti_at_stripe_addr(cell.y,2u*cell.x),0u);
#else
    uint slot=cell.x+cell.y*ti_at_half_size().x;
    if(ti_at_spread_votes() && slot<lights)records.Store(ti_at_vote_addr(slot+1u),0u);
#endif
    uint base=ti_at_pixel(origin);
    uint seed=ti_at_hash(base^frame);
    uint2 group=0;
    [unroll]for(uint i=0u;i<16u;i++){
        int2 delta=int2(i&3u,i>>2)-1;
        float influence=all(uint2(delta)<2u)?1.0f:TI_AT_FADE;
        group=ti_at_merge(group,patchVotes[patchIndex+(i&3u)+(i>>2)*18u],influence,seed+i);
    }
    if(group.x==0u)group.x=ti_at_global(seed+16u);
    records.Store2(base+16u,group);
}
uint2 ti_at_near(int2 q){
    return records.Load2(ti_at_pixel(ti_at_bound(q)&~1u)+16u);
}
uint ti_at_compact(uint id){
    uint rec=records.Load(ti_at_counts()+4u*id);
    return ti_at_run(ti_at_leader(id-1u,rec),ti_at_width(rec));
}
groupshared uint keys[128];
// Reuse the barriers of the local sort to aggregate votes before
// exporting them to the view-wide bins. Different keys with the same
// low bits still vote for their own light in the original table.
groupshared uint localId[64];
groupshared uint localVotes[64];
groupshared uint totalVotes;
#if TI_AT_STRIPED_VOTES
// Keep adjacent tiles from serializing on the same global counter.
#define TI_AT_WRITE_VOTE(id,tile) ti_at_stripe_addr(id,tile)
#define TI_AT_WRITE_TOTAL(tile) ti_at_stripe_addr(0u,tile)
#else
#define TI_AT_WRITE_VOTE(id,tile) ti_at_vote_addr(id)
#define TI_AT_WRITE_TOTAL(tile) ti_at_bins()
#endif
#if TI_AT_INDEXED_REDUCTION
groupshared uint tileFrequency[256];
#endif
[numthreads(8,8,1)]
void nee_reduce(uint2 p:SV_DispatchThreadID,uint lane:SV_GroupIndex,uint2 g:SV_GroupID){
    int2 q=int2(p)-int2(ti_at_shift(frame));
    uint2 vote=ti_at_read(q);
    uint id=vote.x&~TI_AT_FAR;
    bool eligible=id!=0u && all(uint2(q)<extent);
    localId[lane]=0u;
    localVotes[lane]=0u;
    if(lane==0u)totalVotes=0u;
#if TI_AT_INDEXED_REDUCTION
    [unroll]for(uint i=0u;i<4u;++i)tileFrequency[lane+64u*i]=0u;
#endif
    GroupMemoryBarrierWithGroupSync();
    uint tile=g.x+ti_at_grid().x*g.y;
    if(eligible){
        uint bin=id&63u;
        uint owner;
        InterlockedCompareExchange(localId[bin],0u,id,owner);
        if(owner==0u || owner==id)InterlockedAdd(localVotes[bin],1u);
        else records.InterlockedAdd(TI_AT_WRITE_VOTE(id,tile),1u);
        InterlockedAdd(totalVotes,1u);
    }
    uint addr=ti_at_tiles()+tile*512u;
    uint seed=ti_at_hash(tile*64u+lane+frame*0x9e3779b9u);
    uint2 core=ti_at_merge(int(vote.x)>0?vote:uint2(0,0),ti_at_near(q),TI_AT_FADE,seed);
    if(core.x==0u)core.x=ti_at_global(seed+1u);
    // Cover the immediate 8x8 receivers and stratify the remaining half
    // over a 32x32 neighborhood. Repeated keys retain their multiplicity.
    int2 cell=int2(lane&7u,lane>>3);
    int2 halo=q+cell*3-12+int2(seed&3u,(seed>>2)&3u);
    keys[lane]=ti_at_compact(core.x);
    keys[lane+64u]=ti_at_compact(ti_at_near(halo).x);
#if TI_AT_INDEXED_REDUCTION
    InterlockedAdd(tileFrequency[keys[lane]],1u);
    InterlockedAdd(tileFrequency[keys[lane+64u]],1u);
#endif
    GroupMemoryBarrierWithGroupSync();
    if(lane==0u && totalVotes!=0u)records.InterlockedAdd(TI_AT_WRITE_TOTAL(tile),totalVotes);
    if(localId[lane]!=0u)records.InterlockedAdd(TI_AT_WRITE_VOTE(localId[lane],tile),localVotes[lane]);
    [loop]for(uint width=2;width<=128;width*=2){
        [loop]for(uint gap=width/2;gap>0;gap/=2){
            uint a=lane+(lane&~(gap-1u)),b=a+gap;
            uint x=keys[a],y=keys[b];
            keys[a]=(a&width)?max(x,y):min(x,y);
            keys[b]=(a&width)?min(x,y):max(x,y);
            GroupMemoryBarrierWithGroupSync();
        }
    }
    [unroll]for(uint pair=0;pair<2u;pair++){
        uint i=lane+pair*64u;
        uint key=keys[i];
#if TI_AT_INDEXED_REDUCTION
        uint scaledMass=0u;
        if(i<lights){
            uint rec=records.Load(ti_at_counts()+4u*(i+1u));
            uint width=ti_at_width(rec);
            uint run=ti_at_run(ti_at_leader(i,rec),width);
            // count / (128 * width) is exact for these aligned runs.
            scaledMass=tileFrequency[run]<<(7u-(rec>>24u));
        }
        records.Store(addr+4u*i,(scaledMass<<16u)|(key<<8u)|tileFrequency[key]);
#else
        // Pack run and multiplicity. Every duplicate reports
        // the same mass, no matter which index the sampler visited.
        uint lo=0,hi=0;
        [unroll]for(uint k=128u;k>0;k>>=1){
            if(keys[min(127u,lo+k-1u)]<key)lo+=k;
            if(hi+k<=128u && keys[min(127u,hi+k-1u)]<=key)hi+=k;
        }
        records.Store(addr+4u*i,(key<<8)|(hi-lo));
#endif
    }
}
