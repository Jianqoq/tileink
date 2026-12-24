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
[numthreads(8,8,1)]
void nee_counts(uint2 g:SV_GroupID,uint lane:SV_GroupIndex){
    uint group=g.x+128u*g.y;
    uint i=64u*group+lane;
    uint n=0;
    if(i<lights){
        uint leaf=uint(hierarchy.Load(int3(ti_node_at(base+i,2),0)).y);
        float2 root=power(1u), flux=power(base+leaf);
        // Distant and finite emitters have different physical units.
        float2 relative=flux/max(root,1e-30f);
        float q=(relative.x+relative.y)/max(1u,uint(root.x>0)+uint(root.y>0));
        if(continuous!=0u){
            uint votes=history.Load(ti_at_bins());
            if(votes!=0u)q=lerp(q,float(history.Load(ti_at_bins()+4u*(i+1u)))/float(votes),0.5f);
        }
        uint budget=min(lights*16u,3145728u);
        n=1u+min(262143u,uint(saturate(q)*float(budget-lights)));
        records.Store(ti_at_counts()+4u*(i+1u),n);
        records.Store(ti_at_bins()+4u*(i+1u),0);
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
