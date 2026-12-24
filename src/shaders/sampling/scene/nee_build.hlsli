// Deterministic integer scan. Every live source receives support, including
// a textured triangle whose initial quadrature happened to miss its light.
RWByteAddressBuffer records:register(u1);
ByteAddressBuffer history:register(t2);
Texture2D<float4> hierarchy:register(t3);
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
float2 power(uint node){
    uint2 a=ti_node_at(node,0);
    return float2(hierarchy.Load(int3(a,0)).w,hierarchy.Load(int3(a+uint2(0,1),0)).w);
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
[numthreads(8,8,1)]
void nee_counts(uint2 g:SV_GroupID,uint lane:SV_GroupIndex){
    uint group=g.x+128u*g.y;
    uint i=64u*group+lane;
    uint id=0;
    float4 lo=0,hi=0,stat=0;
    bool isFiniteLight=false;
    if(i<lights){
        uint leaf=uint(hierarchy.Load(int3(ti_node_at(base+i,2),0)).y);
        float2 root=power(1u),flux=power(base+leaf);
        float4 rgb=sources.Load(int3(ti_emitter_at(i,0),0));
        float4 pos=sources.Load(int3(ti_emitter_at(i,1),0));
        float4 a=sources.Load(int3(ti_emitter_at(i,2),0));
        float4 b=sources.Load(int3(ti_emitter_at(i,3),0));
        uint kind=uint(rgb.w);
        isFiniteLight=kind>0u && kind<6u;
        bool triangleLight=kind==4u || kind==5u;
        if(triangleLight)id=uint(sources.Load(int3(ti_emitter_at(i,4),0)).y)+1u;
        float area=kind>=3u?length(cross(a.xyz,b.xyz))*(triangleLight?0.5f:1.0f):0.0f;
        float3 extent3=kind==3u?0.5f*(abs(a.xyz)+abs(b.xyz)):0;
        float3 corner=pos.xyz-(triangleLight?(a.xyz+b.xyz)/3.0f:0);
        lo=float4(corner+(triangleLight?min(0,min(a.xyz,b.xyz)):-extent3),flux.x);
        hi=float4(corner+(triangleLight?max(0,max(a.xyz,b.xyz)):extent3),flux.x);
        float2 relative=flux/max(root,1e-30f);
        float q=(relative.x+relative.y)/max(1u,uint(root.x>0)+uint(root.y>0));
        uint tag=signature(rgb,pos,a,b);
        uint addr=ti_at_signatures()+4u*i;
        records.Store(addr,tag);
        if(continuous!=0u){
            uint votes=history.Load(ti_at_bins());
            if(tag!=history.Load(addr)){
                // Ignore stale votes at changed slots and prioritize discovery.
                q*=1.5f;
            }else if(votes!=0u){
                q=lerp(q,float(history.Load(ti_at_bins()+4u*(i+1u)))/float(votes),0.5f);
            }
        }
        stat=float4(area,flux.x,q,0);
        records.Store(ti_at_bins()+4u*(i+1u),0);
    }
    float4 kept=stat;
    float3 center=(lo.xyz+hi.xyz)*0.5f;
    float radius2=0.25f*dot(hi.xyz-lo.xyz,hi.xyz-lo.xyz);
    uint lod=0u;
    [unroll]for(uint level=1u;level<=6u;level++){
        bounds_lo[lane]=lo;bounds_hi[lane]=hi;energy[lane]=stat;owner[lane]=id;
        GroupMemoryBarrierWithGroupSync();
        uint j=lane^(1u<<(level-1u));
        float4 lower=min(lo,bounds_lo[j]),upper=max(hi,bounds_hi[j]);
        float4 merged=stat+energy[j];
        uint adjacent=owner[j];
        GroupMemoryBarrierWithGroupSync();
        // Thin triangles can fail the compactness test individually yet
        // form a compact surface together. Test each scale independently.
        lo=lower;hi=upper;stat=merged;
        if(adjacent!=id)id=0u;
        float3 span=upper.xyz-lower.xyz;
        if(id!=0u && lower.w>0 && upper.w<=32.0f*lower.w &&
           dot(span,span)<=16.0f*merged.x){
            kept=merged;lod=level;
            center=(hi.xyz+lo.xyz)*0.5f;
            radius2=0.25f*dot(span,span);
        }
    }
    uint n=0;
    if(i<lights){
        // Sum(q) <= 1.5 current + 0.5 past. Reserve one proxy per run,
        // even for an emissive map whose initial quadrature missed a texel.
        uint budget=min(lights*16u,3145728u);
        uint count=1u+min(262143u,uint(saturate(kept.z*0.5f)*float(budget-lights)));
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
    if(i==0u)records.Store(ti_at_bins(),0);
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
    if(group*64u>=lights)return;
    uint first=records.Load(ti_at_blocks()+group*4u);
    uint key=min(group*64u+lane,lights-1u);
    sums[lane]=records.Load(ti_at_ends()+4u*key);
    GroupMemoryBarrierWithGroupSync();
    for(uint i=lane;i<sums[63];i+=64u){
        uint id=0;
        [unroll]for(uint k=32;k!=0;k>>=1)if(sums[id+k-1u]<=i)id+=k;
        records.Store(ti_at_proxies()+4u*(first+i),group*64u+id);
    }
}
