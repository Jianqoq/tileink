if(any(p>=settings.region.xy))return;
uint2 row=uint2(0,settings.region.y);
float4 hit=TI_LOAD(receivers,p+3u*row);
float4 surface=TI_LOAD(receivers,p);
uint2 face=uint2(TI_LOAD(receivers,p+row).xy);
bool work=hit.w>0.0f && settings.region.z>0u;
#if TI_REUSE_STAGE!=0
TiLightWalk walk=ti_light_walk(hit.xyz,surface.xyz,face,0u,1u,p);
TiLightPool pool=(TiLightPool)0;
#endif
#if TI_REUSE_STAGE==1
TiMoments moments=(TiMoments)0;
if(work){
    uint2 prior;
    bool valid=ti_di_history(p,surface,face,prior);
    TiAllocation b=ti_allocate(p,prior,valid);
    for(uint i=0;i<b.total;i++){
        float4 item=ti_propose(p,walk.position,walk.normal,settings.options.w+i);
        float target=ti_light_offer(pool,item,1.0f,walk,ti_replace(p,i));
        if(b.mode==3u)ti_observe(moments,target*item.w);
    }
    if(valid){
        if(b.mode==3u){
            // A high prior variance increases this frame's work. Mixing
            // by that random count would then downweight that same prior.
            float m=min(TI_LOAD(donors,prior+2u*row).z,float(settings.features.y));
            ti_light_offer(pool,TI_LOAD(donors,prior),float(b.total),walk,ti_replace(p,64u));
            pool.state.sum*=float(b.total+uint(m))/float(2u*b.total);
            pool.state.count=b.total+uint(m);
        }else ti_reuse_neighbor(pool,p,int2(prior),walk,surface,64u);
    }
}
TI_STORE(p,ti_finish(pool));
TI_STORE(p+row,surface);
TI_STORE(p+2u*row,float4(float2(face),float(pool.state.count),ti_variation(moments)));
#else
float4 ray=0, source=0, proposal=0;
if(work){
#if TI_REUSE_STAGE==2
    float4 candidate=TI_LOAD(donors,p);
    if(settings.features.z!=0u){
        ti_light_offer(pool,candidate,ti_adaptive()?1.0f:TI_LOAD(donors,p+2u*row).z,walk,0.0f);
        uint offset=uint(ti_replace(p,65u)*8.0f);
        for(uint i=0;i<settings.features.z;i++){
            uint k=(offset+3u*i)%8u;
            if(k>=4u)k++;
            int2 q=int2(p)+int2(k%3u,k/3u)-1;
            ti_reuse_neighbor(pool,p,q,walk,surface,66u+i);
        }
        candidate=ti_finish(pool);
    }
#else
    float4 candidate=ti_propose(p,hit.xyz,surface.xyz,settings.options.w);
#endif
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
#endif
}
