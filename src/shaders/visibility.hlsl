// Stable segmented scan, one group per 16 KiB constant window.
ByteAddressBuffer candidates : register(t0);
RWByteAddressBuffer visible : register(u1);
ByteAddressBuffer params : register(t2);
// Pack four ballots per 128-instance window. Shared atomics work on devices
// with different wave sizes. Inclusive rank keeps original draw order, even
// when a material range starts or ends in the middle of a word.
groupshared uint mask[WINDOW/32];
uint rank_inclusive(uint i){
    uint bits=0;
    [unroll] for(uint w=0;w<WINDOW/32;w++){
        uint valid=w<(i>>5)?0xffffffffu:(w==(i>>5)?0xffffffffu>>(31u-(i&31u)):0u);
        bits+=countbits(mask[w]&valid);
    }
    return bits;
}

float4x4 projection(uint addr){
    return transpose(float4x4(asfloat(params.Load4(addr)),asfloat(params.Load4(addr+16)),
        asfloat(params.Load4(addr+32)),asfloat(params.Load4(addr+48))));
}
/* PROJECTED */
#if HIZ
ByteAddressBuffer hierarchy : register(t3);
bool hidden(float4x4 m,float3 a,float3 b,float2 size){
    float2 lo=size,hi=0;
    float nearest=1;
    [unroll]for(uint i=0;i<8;i++){
        float3 p=float3((i&1)?a.x:b.x,(i&2)?a.y:b.y,(i&4)?a.z:b.z);
        float4 h=mul(m,float4(p,1));
        if(h.w<=0.00001f||h.z<=0||!all(isfinite(h)))return false;
        float2 xy=(h.xy/h.w*float2(0.5f,-0.5f)+0.5f)*size;
        lo=min(lo,xy);hi=max(hi,xy);nearest=min(nearest,h.z/h.w);
    }
    // Expand by a full pixel. Large or ambiguous regions remain visible.
    uint2 l=uint2(clamp(lo-1,0,size-1)),r=uint2(clamp(hi+1,0,size-1));
    // Choose the finest grid covering the box in at most 4x4 cells.
    // Larger bounds remain visible when even the coarsest grid is too fine.
    uint shift=2;
    if(any((r>>2)-(l>>2)>3))shift=4;
    if(any((r>>4)-(l>>4)>3))shift=6;
    if(any((r>>6)-(l>>6)>3))shift=8;
    l>>=shift;r>>=shift;
    if(any(r-l>3))return false;
    uint stride=(uint(size.x)+15)/16;
    uint base=0;
    if(shift>=6){
        base=17*stride*((uint(size.y)+15)/16);
        stride=(stride+15)/16;
        shift-=4;
    }
    for(uint y=l.y;y<=r.y;y++)for(uint x=l.x;x<=r.x;x++){
        uint2 tile=shift==2?uint2(x,y)/4:uint2(x,y);
        uint j=shift==2?(y%4)*4+x%4:16;
        float z=asfloat(hierarchy.Load(4*(base+(tile.y*stride+tile.x)*17+j)));
        if(nearest<=z+0.00002f)return false;
    }
    return true;
}
#endif
#if MESHLETS
#if FEEDBACK
RWByteAddressBuffer requests : register(u4);
#endif
// Both sides of a parent/child cut use the same bounds and accumulated
// error. No stochastic choice or cross-page synchronization is needed.
bool refine_page(float4x4 clip,uint offset,float3 screen){
    float4 lo=asfloat(params.Load4(offset));
    if(lo.w<=0.0f)return false;
    float3 hi=asfloat(params.Load3(offset+16));
    return projected_scale(clip,lo.xyz,hi,screen.xy)*lo.w>screen.z;
}
bool visible_cluster(float4x4 clip,float3 a,float3 b,float2 size){
    if(outside(clip,a,b))return false;
#if HIZ
    if(hidden(clip,a,b,size))return false;
#endif
    return true;
}
// Adjacent triangles in one refinement span need just one argument:
// neither, left only, right only, or their ordered concatenation.
[numthreads(WINDOW,1,1)]
void compact(uint i:SV_DispatchThreadID){
    if(i>=params.Load(12))return;
    float3 cfg=asfloat(params.Load3(0));
    uint4 lo=candidates.Load4(i*64),hi=candidates.Load4(i*64+16);
    uint4 lo2=candidates.Load4(i*64+32),hi2=candidates.Load4(i*64+48);
    uint offset=16+lo2.w*128;
    float4x4 clip=projection(offset);
    uint n=hi.w&65535u, m=hi.w>>16;
    bool keep=!refine_page(clip,offset+64,cfg);
    if(params.Load(offset+108)!=0)keep=keep&&refine_page(clip,offset+96,cfg);
    bool left=keep&&visible_cluster(clip,asfloat(lo.xyz),asfloat(hi.xyz),cfg.xy);
    bool right=keep&&m!=0&&visible_cluster(clip,asfloat(lo2.xyz),asfloat(hi2.xyz),cfg.xy);
    uint count=(left?n:0)+(right?m:0);
    uint first=lo.w+(!left&&right?n:0);
#if FEEDBACK
    if(count!=0&&hi2.w!=0)requests.InterlockedOr(4*(hi2.w-1),1);
#endif
    visible.Store4(i*ARG_BYTES,uint4(count,1u,first,0u));
    visible.Store(i*ARG_BYTES+16,0);
}
#else
[numthreads(WINDOW,1,1)]
void compact(uint3 tid:SV_DispatchThreadID,uint lane:SV_GroupIndex){
    uint i=tid.x;
    uint bytes;
    candidates.GetDimensions(bytes);
    uint capacity=bytes/CANDIDATE;
    uint planes=uint(asfloat(params.Load(152)));
    uint index=tid.y*capacity+i;
    uint view=160+tid.y*144;
    uint base=CANDIDATE*i;
    uint4 low=candidates.Load4(base+STRIDE);
    uint4 high=candidates.Load4(base+STRIDE+16);
    float4x4 model=transpose(float4x4(asfloat(candidates.Load4(base)),
        asfloat(candidates.Load4(base+16)),asfloat(candidates.Load4(base+32)),asfloat(candidates.Load4(base+48))));
    float3 a=asfloat(low.xyz),b=asfloat(high.xyz);
    float4 cfg=asfloat(params.Load4(128));
    bool shadow=params.Load(144)!=0;
    // Cull against the actual face, then transform to its atlas slot.
    // The packed projection has a much wider clip region than one page.
    float4x4 clip=mul(projection(planes!=0?view:(shadow?64:0)),model);
    float4 attr=asfloat(candidates.Load4(base+112));
    bool posed=abs(attr.z)>1.5f;
    uint flags=candidates.Load(base+STRIDE+40);
    bool blend=(flags&1u)!=0;
    bool participate=true;
    if(shadow||cfg.w==2)participate=flags==0;
    else if(cfg.w==1||cfg.w==3||cfg.w==8)participate=!blend;
    else if(cfg.w==4||cfg.w==5)participate=blend;
    bool keep=high.w!=0&&participate&&(posed||!outside(clip,a,b));
    float2 error=asfloat(candidates.Load2(base+STRIDE+32));
    if(keep&&any(error>0)){
        uint axis=candidates.Load(base+STRIDE+44);
        // Independent indirect windows can select a different mesh per tile.
        float tile=asfloat(params.Load(148));
        float scale=projected_error_scale(clip,a,b,shadow?float2(tile,tile):cfg.xy,axis);
        if(tile>0)scale=max(scale,projected_error_scale(mul(projection(shadow?0:64),model),
            a,b,shadow?cfg.xy:float2(tile,tile),axis));
        keep=(error.x==0||scale*error.x<=cfg.z)&&(error.y==0||!(scale*error.y<=cfg.z));
    }
#if HIZ
    if(keep&&!posed&&hidden(clip,a,b,cfg.xy))keep=false;
#endif
    if(lane<WINDOW/32)mask[lane]=0;
    GroupMemoryBarrierWithGroupSync();
    if(keep)InterlockedOr(mask[lane>>5],1u<<(lane&31u));
    GroupMemoryBarrierWithGroupSync();
    uint first=low.w&255u,last=low.w>>8;
    uint prior=first==0?0:rank_inclusive(first-1);
    uint sum=rank_inclusive(lane);
    if(keep){
        uint dst=(index-lane+first+sum-prior-1)*STRIDE;
        if(planes!=0)clip=mul(projection(view+64),model);
        float4x4 cols=transpose(clip);
        [unroll]for(uint col=0;col<4;col++)visible.Store4(dst+16*col,asuint(cols[col]));
        [unroll]for(uint k=4;k<7;k++)visible.Store4(dst+16*k,candidates.Load4(base+16*k));
        attr.y=cfg.w;
        if(cfg.w!=6)attr.w=planes!=0?asfloat(params.Load(view+128)):asfloat(params.Load(156));
        visible.Store4(dst+112,asuint(attr));
    }
    if(high.w!=0&&lane==first){
        uint args=capacity*max(1u,planes)*STRIDE+index*ARG_BYTES;
        visible.Store4(args,uint4(high.w,rank_inclusive(last)-prior,0,0));
        visible.Store(args+16,0);
    }
}
#endif
