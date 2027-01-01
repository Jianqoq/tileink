// Deterministic integer scan. Every live source receives support, including
// a textured triangle whose initial quadrature happened to miss its light.
RWByteAddressBuffer records:register(u1);
ByteAddressBuffer history:register(t2);
Texture2D<float4> distribution:register(t3);
groupshared uint sums[64];
uint scan(uint count,uint lane){
    sums[lane]=count;
    GroupMemoryBarrierWithGroupSync();
    [unroll]for(uint k=1;k<64;k*=2){
        uint add=lane>=k?sums[lane-k]:0u;
        GroupMemoryBarrierWithGroupSync();
        sums[lane]+=add;
        GroupMemoryBarrierWithGroupSync();
    }
    return sums[lane];
}
Texture2D<float4> sources:register(t4);

[numthreads(8,8,1)]
void nee_clear(uint2 g:SV_GroupID,uint lane:SV_GroupIndex){
    uint i=(g.x+128u*g.y)*64u+lane;
    if(i<ti_at_cells())records.Store(ti_at_seeds()+4u*i,0);
}

// Rebuild these proposals from the current emitters before any path runs.
// A cell stores one nearby cluster, with a deterministic tie break.
// All other lights, including off-screen sources, retain global support.
void seed_cells(uint key,float3 center,float flux,float radius2){
    float3 delta=center-eye.xyz;
    float pitch=ti_at_pitch(delta,pixel,perspective);
    float3 p=delta/pitch;
    int3 cell=int3(floor(p));
    float size2=radius2/(pitch*pitch);
    // A weighted race lets several small light patches share a cell over
    // successive frames. Its winner is known before any paths are sampled.
    uint h=key+frame*0x9e3779b9u;
    h=(h^(h>>16))*0x7feb352du;
    h=(h^(h>>15))*0x846ca68bu;
    float race=-log((float(h>>9)+0.5f)/8388608.0f);
    flux/=race;
    [loop]for(int z=-1;z<=1;z++)
    [loop]for(int y=-1;y<=1;y++)
    [loop]for(int x=-1;x<=1;x++){
        int3 at=cell+int3(x,y,z);
        float3 d=p-(float3(at)+0.5f);
        float importance=flux/max(0.125f+dot(d,d),size2);
        uint priority=uint(clamp(1024.0f+16.0f*log2(max(importance,1e-30f)),1.0f,2047.0f));
        records.InterlockedMax(ti_at_cell(at,pitch),(priority<<21)|(key+1u));
    }
}

uint signature(float4 rgb,float4 pos,float4 a,float4 b){
    // Include spot direction, emitter shape and the mapped power estimate.
    uint4 h=asuint(rgb);
    h=(h^asuint(pos))*0x7feb352du;
    h=(h^asuint(a))*0x846ca68bu;
    h=(h^asuint(b))*0x9e3779b9u;
    return h.x^((h.y<<7)|(h.y>>25))^((h.z<<13)|(h.z>>19))^((h.w<<23)|(h.w>>9));
}

// Adjacent primitives can share one sampling entry if they form a compact
// patch with comparable energy. A failed merge leaves the finer runs intact.
// All lanes in a run reduce the same statistics, including its feedback.
groupshared float4 bounds_lo[64],bounds_hi[64],energy[64];
groupshared uint owner[64];
groupshared float3 signed_area[64];
uint ti_at_previous_votes(uint id){
#if TI_AT_STRIPED_VOTES
    uint sum=0u;
    [unroll]for(uint stripe=0u;stripe<TI_AT_VOTE_STRIPES;stripe+=2u){
        uint2 pair=history.Load2(ti_at_stripe_addr(id,stripe));
        sum+=pair.x+pair.y;
    }
    return sum;
#else
    return history.Load(id==0u?ti_at_bins():ti_at_vote_addr(id));
#endif
}
[numthreads(8,8,1)]
void nee_counts(uint2 g:SV_GroupID,uint lane:SV_GroupIndex){
    uint group=g.x+128u*g.y;
    uint i=64u*group+lane;
    uint id=0;
    float4 lo=0,hi=0,stat=0;
    float3 oriented=0;
    bool isFiniteLight=false;
    if(i<lights){
        float2 root=distribution.Load(int3(0,0,0)).xy;
        float2 flux=distribution.Load(int3(ti_power_at(i),0)).xy;
        float4 rgb=sources.Load(int3(ti_emitter_at(i,0),0));
        float4 pos=sources.Load(int3(ti_emitter_at(i,1),0));
        float4 a=sources.Load(int3(ti_emitter_at(i,2),0));
        float4 b=sources.Load(int3(ti_emitter_at(i,3),0));
        uint kind=uint(rgb.w);
        isFiniteLight=kind>0u && kind<6u;
        bool triangleLight=kind==4u || kind==5u;
        if(triangleLight)id=uint(sources.Load(int3(ti_emitter_at(i,4),0)).y)+1u;
        oriented=triangleLight?cross(a.xyz,b.xyz)*0.5f:0;
        float area=kind>=3u?length(cross(a.xyz,b.xyz))*(triangleLight?0.5f:1.0f):0.0f;
        float3 extent3=kind==3u?0.5f*(abs(a.xyz)+abs(b.xyz)):0;
        if(kind==1u||kind==2u)extent3=b.xxx;
        float3 corner=pos.xyz-(triangleLight?(a.xyz+b.xyz)/3.0f:0);
        lo=float4(corner+(triangleLight?min(0,min(a.xyz,b.xyz)):-extent3),flux.x);
        hi=float4(corner+(triangleLight?max(0,max(a.xyz,b.xyz)):extent3),flux.x);
        float q=ti_at_prior(flux,root);
        uint tag=signature(rgb,pos,a,b);
        uint addr=ti_at_signatures()+4u*i;
        records.Store(addr,tag);
        if(continuous!=0u){
            uint votes=ti_at_previous_votes(0u);
            if(tag!=history.Load(addr)){
                // Ignore stale votes at changed slots and prioritize discovery.
                q*=1.25f;
            }else if(votes!=0u){
                q=lerp(q,float(ti_at_previous_votes(i+1u))/float(votes),0.75f);
            }
        }
        stat=float4(area,flux.x,q,0);
#if !TI_AT_STRIPED_VOTES
        if(!ti_at_spread_votes())records.Store(ti_at_vote_addr(i+1u),0);
#endif
    }
    float4 kept=stat;
    float3 center=(lo.xyz+hi.xyz)*0.5f;
    float radius2=0.25f*dot(hi.xyz-lo.xyz,hi.xyz-lo.xyz);
    uint lod=0u;
    [unroll]for(uint level=1u;level<=6u;level++){
        bounds_lo[lane]=lo;bounds_hi[lane]=hi;energy[lane]=stat;owner[lane]=id;signed_area[lane]=oriented;
        GroupMemoryBarrierWithGroupSync();
        uint j=lane^(1u<<(level-1u));
        float4 lower=min(lo,bounds_lo[j]),upper=max(hi,bounds_hi[j]);
        float4 merged=stat+energy[j];
        uint adjacent=owner[j];
        oriented+=signed_area[j];
        GroupMemoryBarrierWithGroupSync();
        // Thin triangles can fail the compactness test individually yet
        // form a compact surface together. Test each scale independently.
        lo=lower;hi=upper;stat=merged;
        if(adjacent!=id)id=0u;
        float3 span=upper.xyz-lower.xyz;
        // Preserve at least 90% of scalar area under vector addition.
        // A compact patch spanning opposite sides wastes draws on back faces.
        if(id!=0u && lower.w>0 && upper.w<=32.0f*lower.w &&
           dot(span,span)<=16.0f*merged.x && dot(oriented,oriented)>=0.81f*merged.x*merged.x){
            kept=merged;lod=level;
            center=(hi.xyz+lo.xyz)*0.5f;
            radius2=0.25f*dot(span,span);
        }
    }
    uint n=0;
    if(i<lights){
        // Sum(q) <= 1.25 current + 0.75 past. Reserve one proxy per run,
        // even for an emissive map whose initial quadrature missed a texel.
        uint count=ti_at_tickets(kept.z,lights);
        records.Store(ti_at_counts()+4u*(i+1u),count|(lod<<24));
        if((lane&((1u<<lod)-1u))==0u){
            n=count;
            if(isFiniteLight && kept.y>0){
                records.Store4(ti_at_shapes()+16u*i,asuint(float4(center,radius2)));
                seed_cells(i,center,kept.y,radius2);
            }
        }
    }
    uint end=scan(n,lane);
    if(i<lights)records.Store(ti_at_ends()+i*4u,end);
    if(lane==0u && group*64u<lights)records.Store(ti_at_blocks()+4u*group,sums[63]);
#if !TI_AT_STRIPED_VOTES
    if(i==0u)records.Store(ti_at_bins(),0);
#endif
}
[numthreads(8,8,1)]
void nee_offsets(uint lane:SV_GroupIndex){
    uint pages=(lights+63u)/64u;
    uint chunk=(pages+63u)/64u;
    uint first=lane*chunk, last=min(first+chunk,pages);
    uint total=0;
    for(uint i=first;i<last;i++)total+=records.Load(ti_at_blocks()+4u*i);
    uint offset=scan(total,lane)-total;
    for(uint j=first;j<last;j++){
        uint n=records.Load(ti_at_blocks()+4u*j);
        records.Store(ti_at_blocks()+4u*j,offset);
        offset+=n;
    }
    if(lane==0u)records.Store(ti_at_counts(),sums[63]);
}
[numthreads(8,8,1)]
void nee_fill(uint2 g:SV_GroupID,uint lane:SV_GroupIndex){
    uint group=g.x+128u*g.y;
    uint pages=(lights+63u)/64u;
    if(group>=pages)return;
    uint total=records.Load(ti_at_counts());
    // Split the output, not the lights. A single bright source can own
    // hundreds of thousands of slots. Charge 64 virtual slots per page
    // so even a chunk of dim lights visits a bounded number of pages.
    uint chunk=(total+pages-1u)/pages+64u;
    uint start=chunk*group,limit=start+chunk;
    if(start>=total+pages*64u)return;
    uint page=0,hi=pages;
    while(page+1u<hi){
        uint mid=(page+hi)/2u;
        if(records.Load(ti_at_blocks()+4u*mid)+mid*64u<=start)page=mid;
        else hi=mid;
    }
    uint offset=records.Load(ti_at_blocks()+4u*page);
    // Page bounds and barriers are uniform within the group. Strip
    // the virtual gap when indexing the original contiguous proxy list.
    while(page<pages){
        uint base=offset+64u*page;
        if(base>=limit)break;
        uint next=page+1u==pages?total:records.Load(ti_at_blocks()+4u*(page+1u));
        uint first=max(start,base)-base,last=min(limit-base,next-offset);
        uint key=min(page*64u+lane,lights-1u);
        sums[lane]=records.Load(ti_at_ends()+4u*key);
        GroupMemoryBarrierWithGroupSync();
        for(uint i=first+lane;i<last;i+=64u){
            uint id=0;
            [unroll]for(uint k=32;k!=0;k>>=1)if(sums[id+k-1u]<=i)id+=k;
            uint light=page*64u+id;
            uint ticket=records.Load(ti_at_counts()+4u*(light+1u));
            uint run=ti_at_run(light,ti_at_width(ticket));
            uint count=min(TI_AT_COUNT_ESCAPE,ticket&0xffffffu);
            records.Store(ti_at_proxies()+4u*(offset+i),run|(count<<21u));
        }
        GroupMemoryBarrierWithGroupSync();
        offset=next;
        page++;
    }
}
