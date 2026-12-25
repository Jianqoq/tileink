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
[numthreads(8,8,1)]
void nee_neighborhood(uint2 cell:SV_DispatchThreadID){
    uint2 origin=cell*2u;
    if(any(origin>=extent))return;
    uint base=ti_at_pixel(origin);
    uint seed=ti_at_hash(base^frame);
    uint2 group=0;
    [unroll]for(uint i=0u;i<16u;i++){
        int2 delta=int2(i&3u,i>>2)-1;
        float influence=all(uint2(delta)<2u)?1.0f:TI_AT_FADE;
        group=ti_at_merge(group,ti_at_read(int2(origin)+delta),influence,seed+i);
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
[numthreads(8,8,1)]
void nee_reduce(uint2 p:SV_DispatchThreadID,uint lane:SV_GroupIndex,uint2 g:SV_GroupID){
    int2 q=int2(p)-int2(ti_at_shift(frame));
    uint2 vote=ti_at_read(q);
    uint id=vote.x&~TI_AT_FAR;
    if(id!=0u && all(uint2(q)<extent)){
        records.InterlockedAdd(ti_at_bins()+4u*id,1u);
        records.InterlockedAdd(ti_at_bins(),1u);
    }
    uint tile=g.x+ti_at_grid().x*g.y;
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
    GroupMemoryBarrierWithGroupSync();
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
        // Pack run and multiplicity. Every duplicate reports
        // the same mass, no matter which index the sampler visited.
        uint lo=0,hi=0;
        [unroll]for(uint k=128u;k>0;k>>=1){
            if(keys[min(127u,lo+k-1u)]<key)lo+=k;
            if(hi+k<=128u && keys[min(127u,hi+k-1u)]<=key)hi+=k;
        }
        records.Store(addr+4u*i,(key<<8)|(hi-lo));
    }
}
