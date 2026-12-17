TiConfig c=settings;
    if(any(p>=c.region.xy))return;
    uint seed=c.options.x;
    uint2 block=p>>3u;
    uint row=ti_pcg(ti_pcg(seed^c.region.w)^ti_pcg(block.x)^block.y)&(c.layout_info.z-1u);
    uint count=c.region.z;
#ifdef TI_FEEDBACK
    TiConfig ctrl=(TiConfig)0;
    ctrl.region=feedback_config.Load4(0);
    ctrl.options=feedback_config.Load4(16);
    ctrl.gates=asfloat(feedback_config.Load4(48));
    ctrl.layout_info=feedback_config.Load4(64);
    float4 state=ti_feedback(ctrl,p);
    feedback_out[p]=state;
    count=uint(state.x);
#elif TI_ALLOCATED
    uint2 budget_pixel=p;
#ifdef TI_GEOMETRY_EVAL
    uint aw,ah;
    allocation.GetDimensions(aw,ah);
    if(any(uint2(aw,ah)!=c.region.xy))budget_pixel=p>>1u;
#endif
    count=clamp(uint(TI_LOAD(allocation,budget_pixel).x),1u,count);
#endif
    TiPool out_pool=ti_zero();
    float sum=0.0f;
#ifdef TI_GEOMETRY_EVAL
    if(TI_LOAD(receivers,p+uint2(0,3u*c.region.y)).w<=0.0f){
        out_pool.record.y=float(count);
        TI_WRITE(p,out_pool);
        return;
    }
#endif
    for(uint s=0u;s<count;s++){
        uint handle;
        float norm;
#if TI_GEOMETRY_POOL
        // Geometry proposals at a hit have unit density, proxy and survival.
        // Select the index with the original RIS coins, then generate only
        // its independent key. Sums through 65536 are exact in float.
        uint selected=0u;
        for(uint k=1u;k<c.layout_info.w;k++){
            float u=ti_draw(ti_address(seed,p,c.region.w,0u,3u,s,2u+k,0u),0u,false).y;
            if(u*float(k+1u)<1.0f)selected=k;
        }
        handle=ti_words(ti_address(seed,p,c.region.w,0u,4u,s,selected,0u),0u,false).x;
        norm=1.0f;
#else
        {
            TiReservoir ris=ti_empty();
            float survival=0.0f;
            for(uint k=0u;k<c.layout_info.w;k++){
                float2 uv=ti_draw(ti_address(seed,p,c.region.w,0u,3u,s,2u+k,0u),0u,false).xy;
#ifdef TI_HARDWARE
                // Independent stream for replay keys, disjoint from the reservoir coin.
                uint key=ti_words(ti_address(seed,p,c.region.w,0u,4u,s,k,0u),0u,false).x;
                float4 entry=float4(key&65535u,key>>16u,1,1);
#else
                uint col=uint(uv.x*float(c.layout_info.y));
                float4 entry=TI_LOAD(bank,uint2(col,row));
#endif
                TiCandidate proposal=ti_propose(c,receivers,p,entry,s);
                float mass=proposal.pdf>0.0f?proposal.proxy/proposal.pdf:0.0f;
                // Rejected proxy samples count towards the original RIS batch.
                if(entry.w<=0.0f||mass<0.0f||!isfinite(mass))mass=0.0f;
                float before=ris.sum;
                ris=ti_add(ris,proposal.key,proposal.proxy,mass,1u,uv.y);
                if(uv.y*(before+mass)<mass)survival=proposal.survival;
            }
            if(ris.target<=0.0f||survival<=0.0f||survival>1.0f)continue;
            if(ti_coin(c,p,7u,s)>=survival)continue;
            handle=ris.handle;
            norm=ti_normalization(ris)/survival;
        }
#endif
        TiPath v=ti_checked(c,ti_evaluate(c,receivers,p,handle,0u,float4(0,0,0,0)),handle);
        float target=ti_luma(v.hit.xyz);
        float mass=(1.0f/float(count))*target*norm;
        float total=sum+mass;
        if(mass>0.0f&&(sum==0.0f||ti_coin(c,p,8u,s)*total<mass)){
#if TI_GEOMETRY_POOL
            out_pool.endpoint=v.endpoint;
#endif
            out_pool.hit=v.hit;
            out_pool.sig=v.sig;
            out_pool.record=float4(float((handle&65535u)+1u),0,target,float(p.x+p.y*c.region.x));
        }
        sum=total;
    }
    out_pool.record.y=float(count);
    if(out_pool.record.x>0.0f){
        out_pool.record.z=sum/out_pool.record.z;
        out_pool.color.xyz=out_pool.hit.xyz*out_pool.record.z;
    }
    TI_WRITE(p,out_pool);
}
