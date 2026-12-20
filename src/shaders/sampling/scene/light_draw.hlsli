if(any(p>=settings.region.xy))return;
uint2 row=uint2(0,settings.region.y);
float4 hit=TI_LOAD(receivers,p+3u*row);
float4 surface=TI_LOAD(receivers,p);
uint2 face=uint2(TI_LOAD(receivers,p+row).xy);
bool work=hit.w>0.0f && settings.region.z>0u;
float4 ray=0, source=0, proposal=0;
if(work){
    float4 candidate=ti_propose(p,hit.xyz,surface.xyz,settings.options.w);
    uint key=uint(candidate.x)-1u;
    TiEmitterRay r=ti_replay(candidate,hit.xyz);
    if(candidate.w>0.0f && r.distance_to_light>0.0f){
        float transmission=ti_light_visibility(hit.xyz,face,r);
        ray=float4(r.direction,r.distance_to_light);
        source=float4(r.emission,TI_LOAD(emitters,ti_emitter_at(key,4)).x);
        proposal=float4(candidate.w,r.density,r.cone,transmission);
    }
}
TI_STORE(p,ray);
TI_STORE(p+row,source);
TI_STORE(p+2u*row,proposal);
}
