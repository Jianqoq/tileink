// Reservoirs live in the product of light ID and unit-square coordinates.
// Use a strictly positive proxy even across backfaces and silhouette changes:
// a donor must retain support everywhere the next receiver might need it.
struct TiLightPool {
    float4 sample_data;
    TiReservoir state;
    TiLightWalk walk;
};
float ti_target(float4 s,float3 pos,float3 n){
    TiEmitterRay r=ti_replay(s,pos);
    float3 energy=r.emission;
    float geometry=1.0f;
    if(r.density>0.0f)geometry=rcp(r.density);
    else if(r.distance_to_light<3e38f)geometry=rcp(max(1e-8f,r.distance_to_light*r.distance_to_light));
    float cosine=max(0.01f,dot(r.direction,n));
    return r.distance_to_light>0.0f?clamp(ti_luma(energy)*cosine*geometry*max(r.cone,0.01f),1e-10f,1e18f):1e-10f;
}
float ti_walk_target(float4 s,TiLightWalk w){
    float t=ti_target(s,w.position,w.normal);
#if TI_LIGHT_STRATEGY != 0
    t*=clamp(w.importance,0.02f,8.0f)*max(w.transmission,0.02f);
#endif
    return t;
}
// Domain-separated random replacement. Do not consume another proposal
// dimension or reuse a grid reservoir's replacement variate.
float ti_replace(uint2 p,uint index){
    uint salt=ti_pcg(settings.options.x^settings.region.w);
    uint pixel=ti_pcg(ti_pcg(salt^p.x)^p.y);
    return ti_unit(ti_pcg(pixel^ti_pcg(index+settings.options.w*128u+0xd13c21u)));
}
// Reuse the common reservoir arithmetic. The offer ordinal distinguishes
// two UVs on the same light even when their light IDs are identical.
float ti_light_offer(inout TiLightPool pool,float4 s,float m,TiLightWalk w,float xi){
    float t=ti_walk_target(s,w);
    uint offer=pool.state.count+1u;
    pool.state=ti_add(pool.state,offer,t,t*s.w*m,uint(m),xi);
    if(pool.state.handle==offer){pool.sample_data=s;pool.walk=w;}
    return t;
}
float4 ti_finish(TiLightPool pool){
    return float4(pool.sample_data.xyz,ti_normalization(pool.state));
}
#if TI_LIGHT_STRATEGY == 0
bool ti_di_history(uint2 p,float4 surface,uint2 face,out uint2 q){
    int2 old=ti_previous(p,settings.region.xy,TI_LOAD(receivers,p+uint2(0,2u*settings.region.y)).xy);
    q=uint2(old);
    if(settings.features.w==0u || any(q>=settings.region.xy))return false;
    uint2 row=uint2(0,settings.region.y);
    float4 info=TI_LOAD(donors,q+2u*row);
    return info.z>0.0f && uint(info.y)==face.y &&
        ti_compatible(surface,TI_LOAD(donors,q+row),uint2(face.x,uint(info.x)),float2(0.1f,0.9f));
}
void ti_reuse_neighbor(inout TiLightPool pool,uint2 p,int2 q,TiLightWalk walk,float4 surface,uint i){
    if(any(q<0)||any(q>=int2(settings.region.xy)))return;
    uint2 row=uint2(0,settings.region.y);
    float4 info=TI_LOAD(donors,uint2(q)+2u*row);
#if TI_REUSE_STAGE==1
    info.z=min(info.z,float(settings.features.y));
#else
    if(info.z>0.0f && ti_adaptive())info.z=1.0f;
    if(!ti_compatible(surface,TI_LOAD(donors,uint2(q)+row),uint2(walk.face.x,uint(info.x)),float2(0.1f,0.9f)))return;
#endif
    if(info.z>0.0f)ti_light_offer(pool,TI_LOAD(donors,uint2(q)),info.z,walk,ti_replace(p,i));
}
#endif
