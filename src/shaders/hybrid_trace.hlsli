if(any(id>=uint2(cfg.size.xy)))return;
    int2 p=int2(id);
    uint mask=uint(cfg.size.w);
    bool nrd=(mask&8u)!=0u;
    float4 z=READ(depth,p);
    float4 diffuse=float4(0,0,0,0),spec=diffuse,motion=diffuse;
    float4 guide=float4(0.5f,0.5f,1,0);
    float distance_z=65504.0f,pen=nrd?65504.0f:1.0f;
    uint blockers=0u;
    float medium_sun=1.0f;
    uint lane_id=id.x+id.y*uint(cfg.size.x);
    if((mask&1u)!=0u && lane_id<uint(cfg.volume.x*cfg.volume.y*cfg.volume.z)){
        // Map one existing lane per fog sample. The grid is bounded by
        // the viewport area even for a one-pixel target.
        uint column=lane_id/uint(cfg.volume.z);
        uint slot=lane_id%uint(cfg.volume.z);
        float2 uv=(float2(column%uint(cfg.volume.x),column/uint(cfg.volume.x))+0.5f)/cfg.volume.xy;
        float2 ndc=uv*float2(2,-2)+float2(-1,1);
        float3 ray=normalize(cfg.cx.xyz*ndc.x+cfg.cy.xyz*ndc.y+cfg.cz.xyz);
        float distance_m=exp2((float(slot)+0.5f)*cfg.volume.w/cfg.volume.z)-1.0f;
        float3 origin=cfg.lo.xyz+ray*distance_m;
        medium_sun=closest_hit(SCENE_PASS origin,cfg.sun.xyz,1.e30f,true).material==0u?1.0f:0.0f;
    }
    bool water=false;
    float4 surface=z.a>0.0f?surface_at(cfg,p,z):float4(0,0,0,0);
    float4 nr=READ(normals,p);
    float3 n=nr.xyz*2.0f-1.0f;
#ifdef TRACED_WATER
    float2 xy=(float2(p)+0.5f)/cfg.size.xy*float2(2,-2)+float2(-1,1);
    float3 sight=cfg.cx.xyz*xy.x+cfg.cy.xyz*xy.y+cfg.cz.xyz;
    if(cfg.lo.y>cfg.sea.x && sight.y<0.0f && (mask&3u)!=0u){
        float scale=length(sight);
        float3 ray=sight/scale;
        float3 hit=wave_crossing(waves,cfg.sea,cfg.lo.xyz,ray,cfg.size.y,z.a>0.0f?surface.w*scale:1e12f);
        if(hit.x>0.0f){
            water=true;
            surface=float4(cfg.lo.xyz+ray*hit.x,hit.x/scale);
            n=wave_normal(wave_at(waves,surface.xz,hit.y),hit.z);
            nr.w=0.045f+0.10f*smoothstep(0.025f,0.6f,hit.y);
        }
    }
#endif
    if(z.a>0.0f||water){
        float3 world=surface.xyz;
        if(!water)n=normalize(n);
        float3 delta=cfg.lo.xyz-world;
        float distance_ws=length(delta);
        float3 v=delta/distance_ws;
        // Convert the residual quantization step to a world-space bound.
        // Saturated correction codes need the full depth uncertainty.
        float uncertainty=water?0.0f:depth_error(z,surface.w,cfg.cw.xy)/surface.w;
        float eps=max(max_rgb(abs(world)),distance_ws)*1.e-5f;
        float3 o=world+n*eps+v*(distance_ws*uncertainty);
        // Raster LOD may lie inside the full-resolution ray scene. Anchor
        // secondary rays on the original surface within the projected
        // error budget. A distant blocker must not become the receiver.
        if(!water && cfg.power.w>0.0f){
            float pixel=2.0f*surface.w*max(length(cfg.cx.xyz)/cfg.size.x,length(cfg.cy.xyz)/cfg.size.y);
            float tolerance=cfg.power.w*pixel;
            RayHit source=closest_hit(SCENE_PASS cfg.lo.xyz,-v,distance_ws+8.0f*tolerance,false);
            if(source.material!=0u && abs(source.t-distance_ws)*max(0.125f,dot(source.n,v))<=tolerance)
                o=cfg.lo.xyz-v*source.t+source.n*eps;
        }
        uint key=permute_bits(id.x+id.y*uint(cfg.size.x))^permute_bits(uint(cfg.size.z));
        if((mask&1u)!=0u){
            for(uint i=0u;i<uint(cfg.counts.x);i++){
                float4 lamp=cfg.lamps[i];
                float3 l=lamp.xyz;
                float limit=1.e30f;
                if(lamp.w>0.0f){
                    l-=o;
                    limit=length(l);
                    if(limit<=eps||limit>=lamp.w)continue;
                    l/=limit;
                }
                if(closest_hit(SCENE_PASS o,l,limit,true).material!=0u)blockers|=1u<<i;
            }
            Axes source=axes_for(cfg.sun.xyz);
            float2 disk=cosine_sample(pair_at(key,1u)).xy*tan(cfg.sun.w);
            float3 l=normalize(to_ws(source,float3(disk,1)));
            RayHit shadow=closest_hit(SCENE_PASS o,l,1.e30f,!nrd);
            if(shadow.material!=0u)pen=nrd?min(32768.0f,0.5f*shadow.t*tan(cfg.sun.w)):0.0f;
        }
        Axes basis=axes_for(n);
        if((mask&2u)!=0u && nr.w<=cfg.cy.w && dot(v,n)>0.0f){
            float3 h=visible_ggx(to_ts(basis,v),max(nr.w*nr.w,0.001f),pair_at(key,3u));
            float3 reflected=reflect(-v,to_ws(basis,h));
            if(dot(reflected,n)>0.0f)spec=incoming(SCENE_PASS o,reflected,eps);
        }
        if(!water && (mask&4u)!=0u)
            diffuse=incoming(SCENE_PASS o,to_ws(basis,cosine_sample(pair_at(key,5u))),eps);
        distance_z=min(65504.0f,surface.w);
        float4 last=cfg.px*world.x+cfg.py*world.y+cfg.pz*world.z+cfg.pw;
        // Unjittered screen motion in UV units, current to previous.
        float2 uv=(float2(p)+0.5f+cfg.cw.zw)/cfg.size.xy;
        if(last.w>0.0f && cfg.size.z>0.0f)
            motion.xy=clamp(last.xy/last.w*float2(0.5f,-0.5f)+0.5f-uv,-2.0f,2.0f);
        if(nrd){
            float3 q=n/dot(abs(n),float3(1,1,1));
            float r=max(nr.w,1.5f/512.0f)*(n.z<0.0f?-1.0f:1.0f);
            guide=float4(float3(q.x+q.y,q.y-q.x,r)*0.5f+0.5f,0);
            diffuse=pack_radiance(diffuse,surface.w,1.0f);
            spec=pack_radiance(spec,surface.w,nr.w);
        }else{
            guide=float4(n,nr.w);
        }
    }
#ifdef RECONSTRUCT_HDR
    WRITE(spec_hit,p,float4(spec.w,0,0,0));
    WRITE(diff_hit,p,float4(diffuse.w,0,0,0));
#endif
    if(!nrd)diffuse.w=diffuse.w>0.0f?1.0f:0.0f;
    WRITE(velocities,p,motion);
    WRITE(directions,p,guide);
    WRITE(view_depth,p,float4(distance_z,0,0,0));
    WRITE(penumbra,p,float4(pen,float(blockers&255u),float(blockers>>8u),medium_sun));
    WRITE(diffuse_light,p,diffuse);
    WRITE(specular_light,p,spec);
