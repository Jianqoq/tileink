// Prefixes are replayed in random-number space. Keep one canonical,
// uniform length measure through every temporal and spatial transfer.
struct TiAllocation { uint total; uint direct; uint mode; uint first; };
struct TiMoments {float mean; float m2; uint n;};
void ti_observe(inout TiMoments m,float v){
    v=min(v,1e16f);
    m.n++;
    float d=v-m.mean;
    m.mean+=d/float(m.n);
    m.m2+=d*(v-m.mean);
}
float ti_variation(TiMoments m){
    return m.n<2u?1.0f:clamp(m.m2/max(1e-30f,float(m.n-1u)*m.mean*m.mean),0.0f,64.0f);
}
float ti_detail(uint2 p){
#if TI_ATLAS > 0
    uint2 size=settings.region.xy;
    uint2 valid=TI_ATLAS==2?size:uint2(2u,3u)*size;
    if(TI_LOAD(surface_inputs,p+valid).w>0.0f){
        float2 mr=saturate(TI_LOAD(surface_inputs,p+uint2(size.x,0)).xy);
        return (1.0f-mr.y)*(0.5f+0.5f*mr.x);
    }
#endif
#if TI_PREFIX == 3 || TI_PREFIX == 4
    uint kind=TI_RAW(5u).x;
    if(kind==2u || kind==3u)return 1.0f;
    if(kind!=0u)return 1.0f-asfloat(TI_RAW(4u)).y;
#endif
    return 0.0f;
}
// Decide before the first current draw. Never stop in response to its
// value. Disocclusions get the full block, even at zero camera motion.
TiAllocation ti_allocate(uint2 p,uint2 prior,bool valid){
#if TI_DYNAMIC
    uint4 cfg=TI_RAW(3u);
#else
    // Fixed Direct needs only the existing dispatch constants.
    uint4 cfg=uint4(0u,settings.features.x,0u,1u);
#endif
    TiAllocation b;
    b.mode=cfg.x;b.total=cfg.y;b.direct=cfg.z;b.first=cfg.w;
    if(b.mode==3u){
        float detail=ti_detail(p);
        if(valid){
            uint2 row=uint2(0,settings.region.y*2u);
            float variance=TI_LOAD(donors,prior+row).w;
            float speed=length(TI_LOAD(receivers,p+row).xy);
            float stress=saturate(0.5f*sqrt(variance)+0.25f*detail+speed/16.0f);
            b.total=cfg.z+uint(round(float(cfg.y-cfg.z)*stress));
        }
        b.direct=b.first>1u?0u:b.total;
#if TI_LIGHT_SEGMENTS > 1
        if(b.first==1u)b.direct=clamp(uint(round(float(b.total)*(0.5f-0.25f*detail))),1u,b.total-1u);
#endif
    }
    return b;
}
bool ti_adaptive(){
#if TI_DYNAMIC
    return TI_RAW(3u).x==3u;
#else
    return false;
#endif
}
#if TI_LIGHT_STRATEGY == 3
uint ti_path_index(uint key,uint count);
float ti_length_probability(){
    return rcp(float(TI_LIGHT_SEGMENTS+1u-TI_RAW(3u).w));
}
// Divide by the mixture, not by the particular technique that won.
// N fixed slots * mixture probability = sum_i(n_i * p_i(length)).
uint ti_allocate_length(TiAllocation b,uint i,uint seed,out float correction){
    uint first=b.first;
    if((b.mode==1u || b.mode==3u) && first==1u)first=2u;
    uint n=TI_LIGHT_SEGMENTS+1u-first;
    uint length_id=1u;
    if(i>=b.direct)length_id=first+ti_path_index(seed^0x27bd435fu,max(n,1u));
    float mass=length_id==1u?float(b.direct):0.0f;
    if(length_id>=first)mass+=float(b.total-b.direct)/float(max(n,1u));
    correction=ti_length_probability()*float(b.total)/mass;
    return length_id;
}
float ti_donor_share(float a,float b,float defense){
    // Adaptive counts depend on past samples. Do not use them again
    // to favor the very histories which triggered more work.
    float mixture=ti_adaptive()?0.5f:b/(a+b);
    return (1.0f-defense)*mixture;
}
float ti_relay_density(float d2,float projected_area,uint objects_count,uint primitives){
    return d2/(float(objects_count)*float(primitives)*projected_area);
}
#endif
