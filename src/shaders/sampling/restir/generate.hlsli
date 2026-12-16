TiConfig c=settings;
    if(any(p>=c.region.xy))return;
    uint seed=c.options.x;
    uint2 block=p>>3u;
    uint row=ti_pcg(ti_pcg(seed^c.region.w)^ti_pcg(block.x)^block.y)&(c.layout_info.z-1u);
    uint count=c.region.z;
#if TI_ALLOCATED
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
    // A single uniform key has proposal mass and survival equal to
    // one for any valid receiver. Retain the exact RNG address and
    // avoid building an intermediate one-entry RIS reservoir.
    bool single=c.layout_info.w==1u;
    if(single && TI_LOAD(receivers,p+uint2(0,3u*c.region.y)).w<=0.0f){
        out_pool.record.y=float(count);
        TI_WRITE(p,out_pool);
        return;
    }
#endif
    for(uint s=0u;s<count;s++){
        uint handle;
        float norm;
#ifdef TI_GEOMETRY_EVAL
        if(single){
            handle=ti_words(ti_address(seed,p,c.region.w,0u,4u,s,0u,0u),0u,false).x;
            norm=1.0f;
        }else
#endif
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
