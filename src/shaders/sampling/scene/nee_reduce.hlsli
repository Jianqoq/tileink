// Each pixel votes once with a contribution-weighted light. Build one
// sorted 128-entry distribution per jittered tile. A pixel reprojects to
// the corresponding list only after validating its own depth and object.
RWByteAddressBuffer records:register(u1);
groupshared float mass[64];
groupshared uint ids[64];
groupshared uint keys[128];
[numthreads(8,8,1)]
void nee_reduce(uint2 p:SV_DispatchThreadID,uint lane:SV_GroupIndex,uint2 g:SV_GroupID){
    uint2 q=p-ti_at_shift(frame);
    uint2 v=0;
    if(all(q<extent))v=records.Load2(ti_at_pixel(q)+8u);
    if(v.x!=0){
        records.InterlockedAdd(ti_at_bins()+4u*v.x,1u);
        records.InterlockedAdd(ti_at_bins(),1u);
    }
    // Local tables use the same frame's run membership as their counts.
    // Keep per-primitive global votes so a later split loses no identities.
    uint leader=0;
    if(v.x!=0u)leader=1u+ti_at_leader(v.x-1u,records.Load(ti_at_counts()+4u*v.x));
    ids[lane]=leader;
    mass[lane]=asfloat(v.y);
    GroupMemoryBarrierWithGroupSync();
    [unroll]for(uint k=1;k<64u;k*=2u){
        float part=lane>=k?mass[lane-k]:0;
        GroupMemoryBarrierWithGroupSync();
        mass[lane]+=part;
        GroupMemoryBarrierWithGroupSync();
    }
    uint tile=g.x+ti_at_grid().x*g.y;
    uint addr=ti_at_tiles()+tile*512u;
    uint h=tile+frame*0x9e3779b9u;
    h=(h^(h>>16))*0x7feb352du;
    h=(h^(h>>15))*0x846ca68bu;
    float u=float((h^(h>>16))>>8)*(1.0f/16777216.0f);
    [unroll]for(uint pair=0;pair<2u;pair++){
        uint i=lane+pair*64u;
        float target=mass[63]*min(0.99999994f,(float(i)+u)/128.0f);
        uint j=0;
        [unroll]for(uint k=32;k>0;k>>=1)if(mass[j+k-1u]<=target)j+=k;
        keys[i]=ids[j];
    }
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
        // Pack one-based ID and multiplicity. Every duplicate reports
        // the same mass, no matter which index the sampler visited.
        uint lo=0,hi=0;
        [unroll]for(uint k=128u;k>0;k>>=1){
            if(keys[min(127u,lo+k-1u)]<key)lo+=k;
            if(hi+k<=128u && keys[min(127u,hi+k-1u)]<=key)hi+=k;
        }
        records.Store(addr+4u*i,(key<<8)|(hi-lo));
    }
}
