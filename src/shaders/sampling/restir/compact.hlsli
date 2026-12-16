// All 64 lanes, including padding, participate. Each live job keeps its
// original output lane across compaction. No roulette during replay.
{
    TiPool source=TI_FROM;
    uint key=source.record.x>0.0f?ti_key(source):0u;
#if TI_GEOMETRY_POOL != 1
    uint length=uint(source.sig.z);
    uint prefix=source.sig.w>0.0f?uint(source.sig.w)-1u:length;
    if(c.options.y==0u)prefix=0u;
#endif
    bool accepted=work&&source.record.x>0.0f;
#if defined(TI_GEOMETRY_EVAL) && TI_STAGE==2
    bool cached=accepted && same_receiver;
    accepted=accepted && !cached;
#endif
#if TI_GEOMETRY_POOL == 1
    TiPath v=ti_path(float3(0,0,0),0.0f,0u,false,0u);
    if(accepted)v=ti_checked(c,ti_finish(c,TI_MAP,TI_TO,key,1u,float4(0,0,0,0),source.endpoint),key);
#else
    float4 state=float4(0,0,0,0);
    TiConfig local_cfg=c;
    local_cfg.region.w-=TI_BACK;
#if TI_COMPACT
    for(uint depth=0u;depth<255u;depth++){
        if(lane==0u){TI_RESET;}
        TI_BARRIER;
        bool running=accepted&&depth<prefix;
        if(running){
            uint slot;
            TI_RESERVE(slot);
            jobs[slot]=uint4(TI_TO,key,lane);
            states[lane]=state;
        }
        TI_BARRIER;
        uint width=TI_WIDTH;
        if(width==0u)break;
        if(lane<width){
            uint4 job=jobs[lane];
            uint owner=job.w;
            TiReplay item=ti_trace(local_cfg,TI_MAP,job.xy,job.z,depth,ti_variates(c,job.z,depth),states[owner]);
            states[owner]=item.state;
            success[owner]=item.alive?1u:0u;
        }
        TI_BARRIER;
        if(running){accepted=success[lane]!=0u;state=states[lane];}
        TI_BARRIER;
    }
#else
    for(uint depth=0u;accepted&&depth<prefix;depth++){
        TiReplay item=ti_trace(local_cfg,TI_MAP,TI_TO,key,depth,ti_variates(c,key,depth),state);
        accepted=item.alive;
        state=item.state;
    }
#endif
    TiPath v=ti_path(float3(0,0,0),0.0f,0u,false,0u);
#if TI_GEOMETRY_POOL
    if(accepted)v=ti_checked(local_cfg,ti_finish(local_cfg,TI_MAP,TI_TO,key,length,state,source.endpoint),key);
#else
    if(accepted)v=ti_checked(local_cfg,ti_evaluate(local_cfg,TI_MAP,TI_TO,key,prefix,state),key);
#endif
#endif
#if defined(TI_GEOMETRY_EVAL) && TI_STAGE==2
    if(cached){v.hit=source.hit;v.sig=source.sig;}
#endif
    TI_SHIFT=ti_change(source,source.hit,v.hit,source.sig,v.sig);
}
#if TI_COMPACT
TI_BARRIER;
#endif
