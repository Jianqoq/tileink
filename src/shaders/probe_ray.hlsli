float3 extent=cfg.hi.xyz-cfg.lo.xyz;
    float span=length(extent);
    uint side=uint(cfg.info.z);
    float3 o=cfg.lo.xyz+extent*float3(p.y%side,p.y/side%side,p.y/(side*side))/float(side-1u);
    float3 d=normalize(probe_direction(p.x));
    // Primary surface and direct illumination are invariant between diffuse
    // bounces. Only indirect transport needs the last completed grid.
    uint k0=(p.y*384u+p.x)*2u;
    RayHit hit;
    float3 incident_light=float3(0,0,0);
    bool reuse=cfg.gain.w>0.0f;
    if(reuse){
        float4 surface_hit=LOAD_DIRECT(k0);
        float4 direct=LOAD_DIRECT(k0+1u);
        hit.n=surface_hit.xyz;hit.t=surface_hit.w;
        incident_light=direct.rgb;hit.material=uint(direct.w);
    }else{
        hit=closest_hit(SCENE_PASS o,d,1.e30f,false);
    }
    float4 result=float4(0,0,0,-1);
    if(hit.material!=0u){
        float3 origin=o+d*hit.t+hit.n*(span*1.e-5f);
        if(!reuse){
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
        }
        if(cfg.gain.w==0.0f){
            SAVE_DIRECT(k0,float4(hit.n,hit.t));
            SAVE_DIRECT(k0+1u,float4(incident_light,float(hit.material)));
        }
        if(cfg.info.y>0.0f)incident_light+=cfg.gain.xyz*indirect_at(GRID_PASS origin,hit.n);
        float3 energy=DATA(objects,hit.material+1u).xyz+incident_light*DATA(objects,hit.material).xyz;
        // Smooth only small deviations on directions that remained occupied.
        // New emitters, removed geometry and large changes respond immediately.
        if(cfg.info.y>0.0f && cfg.info.w>0.0f){
            float4 old=FETCH(history,p.x%100u,p.y*4u+p.x/100u);
            float3 residual=old.rgb*cfg.gain.rgb-energy;
            float3 bound=0.08f*energy;
            // Do not drag a previous surface through newly exposed space.
            float2 m=blocker_depth(FETCH(history,90u+p.x/64u,p.y*4u+3u).xyz);
            float diff=min(1.0f,hit.t/span)-m.x;
            float support=saturate(1.0f-diff*diff/(9.0f*max(1.e-6f,m.y-m.x*m.x)));
            energy+=0.375f*support*old.a*clamp(residual,-bound,bound);
        }
        result=float4(clamp(energy,0.0f,65504.0f),min(1.0f,hit.t/span));
    }else if(cfg.gain.w==0.0f){
        SAVE_DIRECT(k0,float4(0,0,0,0));
        SAVE_DIRECT(k0+1u,float4(0,0,0,0));
    }
    STORE(p,result);
