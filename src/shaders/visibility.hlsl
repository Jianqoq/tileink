// One workgroup per 16 KiB vertex constant window. Segments are maximal
// contiguous runs with identical bindings, mesh and index count.
ByteAddressBuffer candidates : register(t0);
RWByteAddressBuffer visible : register(u1);
groupshared uint prefix[WINDOW];

bool outside(float4 p, float3 lo, float3 hi) {
    float3 top=max(p.xyz*lo,p.xyz*hi);
    float margin=0.000002f*(dot(abs(top),float3(1,1,1))+abs(p.w)+1.0f);
    return dot(top,float3(1,1,1))+p.w < -margin;
}

[numthreads(WINDOW,1,1)]
void compact(uint i:SV_DispatchThreadID,uint lane:SV_GroupIndex){
    uint base=CANDIDATE*i;
    uint4 low=candidates.Load4(base+STRIDE);
    uint4 high=candidates.Load4(base+STRIDE+16);
    float4x4 clip=transpose(float4x4(asfloat(candidates.Load4(base)),
        asfloat(candidates.Load4(base+16)),asfloat(candidates.Load4(base+32)),asfloat(candidates.Load4(base+48))));
    float3 a=asfloat(low.xyz),b=asfloat(high.xyz);
    float4 x=clip[0],y=clip[1],z=clip[2],w=clip[3];
    bool rejected=outside(w+x,a,b)||outside(w-x,a,b)||outside(w+y,a,b)||
        outside(w-y,a,b)||outside(z,a,b)||outside(w-z,a,b);
    // Posed vertices can leave the bind-pose box. Always retain them.
    bool keep=high.w!=0 && (!rejected || abs(asfloat(candidates.Load(base+STRIDE-8)))>1.5f);
    uint sum=keep?1:0;
    prefix[lane]=sum;
    GroupMemoryBarrierWithGroupSync();
    [unroll] for(uint step=1;step<WINDOW;step*=2){
        sum += lane>=step ? prefix[max(lane,step)-step] : 0;
        GroupMemoryBarrierWithGroupSync();
        prefix[lane]=sum;
        GroupMemoryBarrierWithGroupSync();
    }
    // Inactive padding lanes also participate in every barrier above.
    uint first=low.w&255u,last=low.w>>8;
    uint prior=first==0 ? 0 : prefix[max(first,1u)-1];
    if(keep){
        uint dst=(i-lane+first+sum-prior-1)*STRIDE;
        [unroll] for(uint col=0;col<STRIDE/16;col++)
            visible.Store4(dst+16*col,candidates.Load4(base+16*col));
    }
    if(high.w!=0 && lane==first){
        uint bytes;
        candidates.GetDimensions(bytes);
        uint args=(bytes/CANDIDATE)*STRIDE+i*ARG_BYTES;
        visible.Store4(args,uint4(high.w,prefix[last]-prior,0,0));
        visible.Store(args+16,0);
    }
}
