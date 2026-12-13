// Stable segmented scan, one group per 16 KiB constant window.
ByteAddressBuffer candidates : register(t0);
RWByteAddressBuffer visible : register(u1);
ByteAddressBuffer params : register(t2);
groupshared uint prefix[WINDOW];

float4x4 projection(uint addr){
    return transpose(float4x4(asfloat(params.Load4(addr)),asfloat(params.Load4(addr+16)),
        asfloat(params.Load4(addr+32)),asfloat(params.Load4(addr+48))));
}
float support(float4 p,float3 lo,float3 hi){
    float3 top=max(p.xyz*lo,p.xyz*hi);
    return dot(top,float3(1,1,1))+p.w+0.000002f*(dot(abs(top),float3(1,1,1))+abs(p.w)+1.0f);
}
bool outside(float4x4 m,float3 a,float3 b){
    float4 x=m[0],y=m[1],z=m[2],w=m[3];
    return support(w+x,a,b)<0||support(w-x,a,b)<0||support(w+y,a,b)<0||
        support(w-y,a,b)<0||support(z,a,b)<0||support(w-z,a,b)<0;
}
// Same conservative perspective derivative as the CPU path, including
// off-axis bounds, non-uniform scales and intersection with the near plane.
float projected_scale(float4x4 m,float3 a,float3 b,float2 size){
    if(outside(m,a,b))return 0;
    float4 x=m[0],y=m[1],w=m[3];
    float nearest=-support(-w,a,b);
    if(nearest<=0||support(-m[2],a,b)>=0)return asfloat(0x7f800000u);
    float2 ndc=float2(max(support(x,a,b),support(-x,a,b)),max(support(y,a,b),support(-y,a,b)))/nearest;
    float2 slope=(float2(length(x.xyz),length(y.xyz))+ndc*length(w.xyz))*size*(0.5f/nearest);
    return length(slope);
}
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
    uint shift=all(r-l<12)?2:4;
    l>>=shift;r>>=shift;
    if(any(r-l>3))return false;
    uint stride=(uint(size.x)+15)/16;
    for(uint y=l.y;y<=r.y;y++)for(uint x=l.x;x<=r.x;x++){
        uint2 tile=shift==2?uint2(x,y)/4:uint2(x,y);
        uint j=shift==2?(y%4)*4+x%4:16;
        float z=asfloat(hierarchy.Load(4*((tile.y*stride+tile.x)*17+j)));
        if(nearest<=z+0.00002f)return false;
    }
    return true;
}
#endif
[numthreads(WINDOW,1,1)]
void compact(uint i:SV_DispatchThreadID,uint lane:SV_GroupIndex){
    uint base=CANDIDATE*i;
    uint4 low=candidates.Load4(base+STRIDE);
    uint4 high=candidates.Load4(base+STRIDE+16);
    float4x4 model=transpose(float4x4(asfloat(candidates.Load4(base)),
        asfloat(candidates.Load4(base+16)),asfloat(candidates.Load4(base+32)),asfloat(candidates.Load4(base+48))));
    float3 a=asfloat(low.xyz),b=asfloat(high.xyz);
    float4 cfg=asfloat(params.Load4(128));
    bool shadow=params.Load(144)!=0;
    float4x4 clip=mul(projection(shadow?64:0),model);
    float4 attr=asfloat(candidates.Load4(base+112));
    bool posed=abs(attr.z)>1.5f;
    bool keep=high.w!=0&&(posed||!outside(clip,a,b));
    float2 error=asfloat(candidates.Load2(base+STRIDE+32));
    if(keep&&any(error>0)){
        float scale=projected_scale(clip,a,b,cfg.xy);
        if(params.Load(148)!=0)scale=max(scale,projected_scale(mul(projection(shadow?0:64),model),a,b,cfg.xy));
        keep=(error.x==0||scale*error.x<=cfg.z)&&(error.y==0||!(scale*error.y<=cfg.z));
    }
#if HIZ
    if(keep&&!posed&&hidden(clip,a,b,cfg.xy))keep=false;
#endif
    uint sum=keep?1:0;
    prefix[lane]=sum;
    GroupMemoryBarrierWithGroupSync();
    [unroll]for(uint step=1;step<WINDOW;step*=2){
        sum+=lane>=step?prefix[max(lane,step)-step]:0;
        GroupMemoryBarrierWithGroupSync();
        prefix[lane]=sum;
        GroupMemoryBarrierWithGroupSync();
    }
    uint first=low.w&255u,last=low.w>>8;
    uint prior=first==0?0:prefix[max(first,1u)-1];
    if(keep){
        uint dst=(i-lane+first+sum-prior-1)*STRIDE;
        float4x4 cols=transpose(clip);
        [unroll]for(uint col=0;col<4;col++)visible.Store4(dst+16*col,asuint(cols[col]));
        [unroll]for(uint k=4;k<7;k++)visible.Store4(dst+16*k,candidates.Load4(base+16*k));
        attr.y=cfg.w;
        if(cfg.w!=6)attr.w=0;
        visible.Store4(dst+112,asuint(attr));
    }
    if(high.w!=0&&lane==first){
        uint bytes;
        candidates.GetDimensions(bytes);
        uint args=(bytes/CANDIDATE)*STRIDE+i*ARG_BYTES;
        visible.Store4(args,uint4(high.w,prefix[last]-prior,0,0));
        visible.Store(args+16,0);
    }
}
