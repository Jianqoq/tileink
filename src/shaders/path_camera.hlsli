if(any(p>=uint2(cfg.extent.xy)))return;
    uint start=uint(cfg.extent.z);
    uint count=uint(cfg.extent.w);
    float distance_m=1.0f;
    float3 sum=float3(0,0,0);
#ifndef FILTER_PATH
    if(start!=0u)sum=FETCH(history,p).rgb*float(start);
#endif
    uint pixel=p.x+uint(cfg.extent.x)*p.y;
    for(uint j=0u;j<count;j++){
        uint key=permute_bits(permute_bits(pixel+BITS(cfg.info.z))^(start+j));
#ifdef FILTER_PATH
        // Use the projection jitter known to the SDK. Additional stochastic
        // primary jitter would desynchronize depth, motion and radiance.
        float2 sub=float2(0.5f,0.5f);
#else
        float2 sub=pair_at(key,11u);
#endif
        float2 uv=(float2(p)+sub)/cfg.extent.xy;
        float2 xy=uv*float2(2,-2)+float2(-1,1);
        float4 h=cfg.cx*xy.x+cfg.cy*xy.y+cfg.cw;
        float3 origin=h.xyz/h.w;
        float3 diff=origin-cfg.lo.xyz;
        float range=length(diff)*(cfg.info.w-1.0f);
#ifdef FILTER_PATH
        PathGuides g;
        float4 sample_hit=follow_path(SCENE_PASS origin,normalize(diff),range,key,g);
        float3 world=cfg.lo.xyz+normalize(diff)*sample_hit.a;
        sample_hit.rgb=write_guides(p,world,sample_hit.rgb,g);
#else
        float4 sample_hit=follow_path(SCENE_PASS origin,normalize(diff),range,key);
#endif
        sum+=sample_hit.rgb;
        // Only live fog needs the primary distance. It consumes alpha before
        // the image enters reconstruction. Offline exports remain opaque.
        if(cfg.hi.z>0.0f)distance_m=sample_hit.a;
    }
    STORE(p,float4(sum/float(start+count),distance_m));
