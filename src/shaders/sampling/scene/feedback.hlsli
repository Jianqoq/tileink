#define TI_FEEDBACK 1
float4 ti_feedback(TiConfig cfg,uint2 p){
    uint2 size=cfg.region.xy;
    uint shift=cfg.layout_info.z;
    // Reproject in full resolution, then address the old feedback cell.
    // Rotate the representative so a thin disocclusion isn't always skipped.
    uint phase=cfg.layout_info.w;
    p=min((p<<shift)+uint2(phase&1u,(phase>>1)&1u)*shift,size-1u);
    uint lo=cfg.region.z, hi=cfg.region.w;
    uint4 policy=cfg.options;
    float2 mv=TI_LOAD(receivers,p+uint2(0,2*size.y)).xy;
    int2 q=ti_previous(p,size,mv);
    bool valid=policy.w!=0 && all(isfinite(mv)) && ti_gate(cfg,receivers,past,p,q);
    if(cfg.layout_info.y!=0 && (objects.Load(12)&2u)!=0)valid=false;
    float4 out_state=float4(hi,0,-1,1);
    if(valid){
        // Subtract as integers before conversion. Vulkan may expose fewer
        // than 64 timestamp bits, so mask the high word after the borrow.
        uint4 t=raw_data.Load4(0);
        uint upper=(t.w-t.y-uint(t.z<t.x))&policy.z;
        float ms=(float(upper)*4294967296.0f+float(t.z-t.x))*asfloat(policy.y);
        float4 old=TI_LOAD(moments,uint2(q)>>shift);
        float confidence=max(1.0f,TI_LOAD(sampled,uint2(q)).y);
        // The rotating representative selects the reprojected block.
        // Observe the whole block, not a different signal every frame.
        float value;
        if(shift!=0){
            uint2 base=(uint2(q)>>1u)<<1u;
            uint2 high=min(base+1u,size-1u);
            uint2 center=uint2(0,size.y);
            float3 mean=TI_LOAD(sampled,base+center).xyz+TI_LOAD(sampled,high+center).xyz
                       +TI_LOAD(sampled,uint2(base.x,high.y)+center).xyz
                       +TI_LOAD(sampled,uint2(high.x,base.y)+center).xyz;
            value=ti_luma(mean*0.25f);
        }else value=ti_luma(TI_LOAD(sampled,uint2(q)+uint2(0,size.y)).xyz);
        // One observation per frame, so use temporal EW variance. A
        // within-frame variance estimate is unavailable and must not be
        // replaced by the previous temporal variance.
        float delta=old.z>=0.0f ? value-old.y : 0.0f;
        // A large innovation relative to the previous spread and sample
        // count shortens the memory. Use the same weight for both moments.
        float v=max(old.z,0.0f);
        float uncertainty=rsqrt(confidence);
        float alpha=delta*delta>9.0f*v+uncertainty*uncertainty ? 0.5f:0.25f;
        float mean_value=value-(1.0f-alpha)*delta;
        float variance=(1.0f-alpha)*(v+alpha*delta*delta);
        float demand=saturate(2.0f*sqrt(variance)+abs(delta)+length(mv)*0.08f+uncertainty);
        // Ignore small timestamp oscillations near the target. Shed work
        // more quickly than we add it to avoid repeatedly overshooting.
        float ratio=ms>0?asfloat(policy.x)/ms:1.0f;
        float error=clamp(ratio-1.0f,-0.5f,0.5f);
        float step=abs(error)<=0.04f?0.0f:error*(error<0?0.375f:0.25f);
        float scale=clamp(old.w+step,0.0f,1.0f);
        // Stable pixels can shed work first. Uncertain and fast-moving
        // surfaces approach the full ceiling when there is time to spare.
        float count=lo+round(float(hi-lo)*scale*(0.25f+0.75f*demand));
        if(isfinite(mean_value) && isfinite(variance) && isfinite(count))out_state=float4(clamp(count,float(lo),float(hi)),mean_value,variance,scale);
    }
    return out_state;
}
