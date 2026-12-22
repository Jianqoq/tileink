// Lin et al., ReSTIR PT Enhanced, section 5. Compute the confidence
// *for the next frame* at the donor's location. Reprojection then reads
// the cap belonging to the chosen donor, including across tile boundaries.
// Only the metadata word changes. The source and frame are immutable.
cbuffer limits : register(b0) { uint2 extent; uint maxHistory; uint reserved; };
RWByteAddressBuffer records : register(u1);

// An 8x8 core with an eight-pixel halo. Linked lists avoid 288 comparisons
// per pixel when relatively few donors are repeated. Hash collisions only
// increase the work: the full (source pixel, source frame) must match.
groupshared uint first[512];
groupshared uint nextIndex[576];
groupshared uint2 sourceId[576];
uint bucket(uint2 id){
    return ((id.x*0x9e3779b9u)^(id.y*0x85ebca6bu))>>23u;
}

[numthreads(8,8,1)]
void pt_duplication(uint2 p:SV_DispatchThreadID,uint lane:SV_GroupIndex){
    [unroll]for(uint i=0;i<8u;i++)first[i*64u+lane]=576u;
    GroupMemoryBarrierWithGroupSync();
    uint2 origin=(p&~7u)-8u;
    [unroll]for(uint k=0;k<9u;k++){
        uint j=k*64u+lane;
        uint2 q=origin+uint2(j%24u,j/24u);
        uint4 header=0;
        if(all(q<extent))header=records.Load4(64u*(q.y*extent.x+q.x));
        // A dark proposal has confidence, but no selected lineage.
        uint2 id=uint2(header.x&0x03ffffffu,header.y);
        if(header.w==0u)id.x=~0u;
        sourceId[j]=id;
        if(id.x!=~0u){
            uint prior;
            InterlockedExchange(first[bucket(id)],j,prior);
            nextIndex[j]=prior;
        }
    }
    GroupMemoryBarrierWithGroupSync();
    if(any(p>=extent))return;
    uint2 center=(p&7u)+8u;
    uint own=center.y*24u+center.x;
    uint2 id=sourceId[own];
    if(id.x==~0u)return;
    uint copies=0u;
    [loop]for(uint i=first[bucket(id)];i<576u;i=nextIndex[i]){
        int2 delta=int2(i%24u,i/24u)-int2(center);
        copies+=uint(i!=own && all(abs(delta)<=8) && all(sourceId[i]==id));
    }
    if(copies==0u)return;
    uint a=64u*(p.y*extent.x+p.x)+60u;
    uint meta=records.Load(a);
    float rate=float(copies)/288.f;
    uint cap=uint(round(lerp(float(maxHistory),1.f,pow(rate,0.1f))));
    uint confidence=min((meta>>8u)&255u,cap);
    records.Store(a,(meta&~0xff00u)|(confidence<<8u));
}
