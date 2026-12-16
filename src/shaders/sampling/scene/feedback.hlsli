    uint2 size=settings.region.xy;
    uint shift=settings.layout_info.z;
    uint2 dst_pixel=p;
    if(any(p>=((size+shift)>>shift)))return;
    // Reproject in full resolution, then address the old feedback cell.
    // Rotate the representative so a thin disocclusion isn't always skipped.
    uint phase=settings.layout_info.w;
    p=min((p<<shift)+uint2(phase&1u,(phase>>1)&1u)*shift,size-1u);
    uint lo=settings.region.z, hi=settings.region.w;
    uint4 policy=settings.options;
    float2 mv=TI_LOAD(receivers,p+uint2(0,2*size.y)).xy;
    int2 q=ti_previous(p,size,mv);
    bool valid=policy.w!=0 && all(isfinite(mv)) && ti_gate(settings,receivers,past,p,q);
    if(settings.layout_info.y!=0 && (objects.Load(12)&2u)!=0)valid=false;
    float4 out_state=float4(hi,0,-1,1);
    if(valid){
        // Subtract as integers before conversion. Vulkan may expose fewer
        // than 64 timestamp bits, so mask the high word after the borrow.
        uint4 t=raw_data.Load4(0);
        uint upper=(t.w-t.y-uint(t.z<t.x))&policy.z;
        float ms=(float(upper)*4294967296.0f+float(t.z-t.x))*asfloat(policy.y);
        float4 old=TI_LOAD(moments,uint2(q)>>shift);
        TiPool observation=ti_pool(sampled,uint2(q),size.y);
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
        }else value=ti_luma(observation.color.xyz);
        // One observation per frame, so use temporal EW variance. A
        // within-frame variance estimate is unavailable and must not be
        // replaced by the previous temporal variance.
        float delta=old.z>=0.0f ? value-old.y : 0.0f;
        float mean_value=value-0.75f*delta;
        float variance=0.75f*(max(old.z,0.0f)+0.25f*delta*delta);
        float confidence=max(1.0f,observation.record.y);
        float demand=saturate(2.0f*sqrt(variance)+abs(delta)+length(mv)*0.08f+rsqrt(confidence));
        float gain=ms>0?clamp(asfloat(policy.x)/ms,0.5f,1.5f):1.0f;
        float scale=clamp(old.w+0.25f*(gain-1.0f),0.0f,1.0f);
        // Stable pixels can shed work first. Uncertain and fast-moving
        // surfaces approach the full ceiling when there is time to spare.
        float count=lo+round(float(hi-lo)*scale*(0.25f+0.75f*demand));
        if(isfinite(mean_value) && isfinite(variance) && isfinite(count))out_state=float4(clamp(count,float(lo),float(hi)),mean_value,variance,scale);
    }
    TI_STORE(dst_pixel,out_state);
}
