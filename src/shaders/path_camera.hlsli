if(any(p>=uint2(cfg.extent.xy)))return;
    uint start=uint(cfg.extent.z);
    uint count=uint(cfg.extent.w);
    float3 sum=float3(0,0,0);
    if(start!=0u)sum=FETCH(history,p).rgb*float(start);
    uint pixel=p.x+uint(cfg.extent.x)*p.y;
    for(uint j=0u;j<count;j++){
        uint key=permute_bits(permute_bits(pixel+BITS(cfg.info.z))^(start+j));
        float2 sub=pair_at(key,11u);
        float2 uv=(float2(p)+sub)/cfg.extent.xy;
        float2 xy=uv*float2(2,-2)+float2(-1,1);
        float4 h=cfg.cx*xy.x+cfg.cy*xy.y+cfg.cw;
        float3 origin=h.xyz/h.w;
        float3 diff=origin-cfg.lo.xyz;
        float range=length(diff)*(cfg.info.w-1.0f);
        sum+=follow_path(SCENE_PASS origin,normalize(diff),range,key);
    }
    STORE(p,float4(sum/float(start+count),1));
