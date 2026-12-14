float3 extent=cfg.hi.xyz-cfg.lo.xyz;
    float span=length(extent);
    uint side=uint(cfg.info.z);
    float3 o=cfg.lo.xyz+extent*float3(p.y%side,p.y/side%side,p.y/(side*side))/float(side-1u);
    float3 d=normalize(probe_direction(p.x));
    RayHit hit=closest_hit(SCENE_PASS o,d,1.e30f,false);
    float4 result=float4(0,0,0,-1);
    if(hit.material!=0u){
        float3 origin=o+d*hit.t+hit.n*(span*1.e-5f);
        float3 incident_light=float3(0,0,0);
        if(cfg.info.y>0.0f)incident_light=indirect_at(GRID_PASS origin,hit.n);
        for(uint j=0u;j<uint(cfg.info.x);j++){
            uint k=uint(cfg.hi.w)+3u*j;
            float4 source=DATA(objects,k);
            float4 rgb=DATA(objects,k+1u);
            float3 toward=source.xyz;
            float range=1.e30f;
            float3 power=rgb.xyz;
            if(source.w>0.0f){
                float3 delta=source.xyz-origin;
                range=length(delta);
                if(range>=source.w||range<=1.e-6f)continue;
                toward=delta/range;
                float t=range/source.w;
                float f=max(0.0f,1.0f-t*t*t*t);
                power*=f*f/(range*range);
                if(rgb.w>=0.0f){
                    float4 cone=DATA(objects,k+2u);
                    float w=saturate((-dot(toward,cone.xyz)-cone.w)/(rgb.w-cone.w));
                    power*=w*w;
                }
            }
            float cosine=dot(hit.n,toward);
            if(cosine>0.0f){
                RayHit occluder=closest_hit(SCENE_PASS origin,toward,range,true);
                if(occluder.material==0u)incident_light+=power*(cosine*0.318309886f);
            }
        }
        float3 energy=DATA(objects,hit.material+1u).xyz+incident_light*DATA(objects,hit.material).xyz;
        result=float4(clamp(energy,0.0f,65504.0f),min(1.0f,hit.t/span));
    }
    STORE(p,result);
