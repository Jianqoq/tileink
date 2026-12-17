// One 8x8 group per dirty page. Compact live keys before upload.
uint pages=settings.region.w;
uint page=p.x/8u;
#if TI_REFIT
page=raw_data.Load(4u*page);
#endif
uint start=page*1024u;
uint n=min(1024u,max(start,settings.region.x)-start);
uint base=settings.region.z,padded=base;
const uint first=settings.region.y;
const float high=3.402823466e38f;
float3 lo=high,hi=-high;
for(uint i=lane;i<n;i+=64u){
    float4 rgb=TI_LOAD(emitters,ti_emitter_at(start+i,0));
    if(rgb.w>0.0f && rgb.w<6.0f && any(rgb.xyz>0.0f)){
        float3 center=TI_LOAD(emitters,ti_emitter_at(start+i,1)).xyz;
        lo=min(lo,center);
        hi=max(hi,center);
    }
}
lows[lane]=float4(lo,0);
highs[lane]=float4(hi,0);
TI_BARRIER;
for(uint stride=32u;stride>0u;stride>>=1u){
    if(lane<stride){
        lows[lane]=min(lows[lane],lows[lane+stride]);
        highs[lane]=max(highs[lane],highs[lane+stride]);
    }
    TI_BARRIER;
}
lo=lows[0].xyz;
hi=highs[0].xyz;
TI_BARRIER;
for(uint i=lane;i<padded;i+=64u){
    uint code=0xffffffffu;
    if(i<n){
        float4 rgb=TI_LOAD(emitters,ti_emitter_at(start+i,0));
        if(any(rgb.xyz>0.0f)){
            code=0x80000000u|i;
            if(rgb.w>0.0f && rgb.w<6.0f){
                float3 pos=TI_LOAD(emitters,ti_emitter_at(start+i,1)).xyz;
                float3 unit=saturate((pos*0.5f-lo*0.5f)/max(hi*0.5f-lo*0.5f,1e-20f));
                uint3 q=uint3(unit*127.0f);
                uint morton=ti_spread_light(q.x)|(ti_spread_light(q.y)<<1u)|(ti_spread_light(q.z)<<2u);
                code=(morton<<10u)|i;
            }
        }
    }
    lows[i].x=asfloat(code);
}
TI_BARRIER;
for(uint span=2u;span<=padded;span<<=1u){
    for(uint step=span>>1u;step>0u;step>>=1u){
        for(uint k=lane;k<padded/2u;k+=64u){
            uint i=k+(k&~(step-1u)),j=i+step;
            uint a=asuint(lows[i].x),b=asuint(lows[j].x);
            if((a>b)==((i&span)==0u)){
                lows[i].x=asfloat(b);
                lows[j].x=asfloat(a);
            }
        }
        TI_BARRIER;
    }
}
// Store the inverse Morton permutation alongside the forward map.
// A BSDF hit knows its emitter key, not its sorted leaf. Reuse reduction
// scratch so querying its probability doesn't require a linear tree scan.
for(uint i=lane;i<base;i+=64u)highs[i].x=0;
TI_BARRIER;
for(uint i=lane;i<base;i+=64u){
    uint code=asuint(lows[i].x);
    if(code!=0xffffffffu)highs[code&1023u].x=float(start+i);
}
TI_BARRIER;
// The two W channels store finite and infinite power separately. Infinite
// lights must not stretch the spatial bounds of a group of local lights.
for(uint i=lane;i<base;i+=64u){
    uint code=asuint(lows[i].x);
    uint key=start+(code&1023u);
    float4 lower=float4(high,high,high,0);
    float4 upper=float4(-high,-high,-high,0);
    if(code!=0xffffffffu){
        float power=ti_flux(emitters,key);
        if(code>=0x80000000u)upper.w=power;
        else{
            float3 center=TI_LOAD(emitters,ti_emitter_at(key,1)).xyz;
            float3 extent=0;
            float kind=TI_LOAD(emitters,ti_emitter_at(key,0)).w;
            if(kind>=3.0f){
                float3 e=TI_LOAD(emitters,ti_emitter_at(key,2)).xyz;
                float3 f=TI_LOAD(emitters,ti_emitter_at(key,3)).xyz;
                extent=0.5f*abs(e)+0.5f*abs(f);
                if(kind>=4.0f)center+=(e+f)/6.0f;
            }
            lower=float4(center-extent,power);
            upper.xyz=center+extent;
        }
    }
    lows[i]=lower;
    float ordinal=highs[i].x;
    highs[i]=upper;
    TI_STORE(ti_node_at(first+start+i,0),lower);
    TI_STORE(ti_node_at(first+start+i,1),upper);
    TI_STORE(ti_node_at(first+start+i,2),float4(code==0xffffffffu?0.0f:float(key+1u),ordinal,0,0));
}
TI_BARRIER;
