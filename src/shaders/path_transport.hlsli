// Sample every punctual source explicitly. Their delta measure does not
// overlap BSDF sampling. Cosine environment samples overlap the BSDF and
// are weighted against escaping continuation rays with the power heuristic.
float3 direct_sources(SCENE_ARGS float3 o,Axes axis,Closure m,float3 v){
    float3 sum=float3(0,0,0);
    for(uint j=0u;j<uint(cfg.info.x);j++){
        uint k=uint(cfg.hi.w)+3u*j;
        float4 light=DATA(objects,k);
        float4 rgb=DATA(objects,k+1u);
        float3 l=light.xyz;
        float far_t=1.e30f;
        float3 power=rgb.xyz;
        if(light.w>0.0f){
            float3 delta=light.xyz-o;
            far_t=length(delta);
            if(far_t>=light.w||far_t<=1.e-6f)continue;
            l=delta/far_t;
            float t=far_t/light.w;
            float f=max(0.0f,1.0f-t*t*t*t);
            power*=f*f/(far_t*far_t);
            if(rgb.w>=0.0f){
                float4 cone=DATA(objects,k+2u);
                float w=saturate((-dot(l,cone.xyz)-cone.w)/(rgb.w-cone.w));
                power*=w*w;
            }
        }
        if(dot(axis.z,l)>0.0f && optical_hit(SCENE_PASS o,l,far_t,true).material==0u)
            sum+=power*evaluate_lobes(m,v,to_ts(axis,l)).xyz;
    }
    return sum;
}
float4 follow_path(SCENE_ARGS float3 o,float3 d,float far_t,uint key
#ifdef FILTER_PATH
    ,out PathGuides g
#endif
){
#ifdef FILTER_PATH
    g=(PathGuides)0;
    g.n=float3(0,0,1);
    g.roughness=1.0f;
#endif
    float camera_hit=20000.0f;
    float3 throughput=float3(1,1,1);
    float3 total=float3(0,0,0);
    float3 absorption=float3(0,0,0);
    float escape=1.0f;
    bool submerged=cfg.sea.w>0.0f && o.y<cfg.sea.x;
    bool solar_disk=true;
    float3 water_source=float3(0,0,0);
    if(submerged)water_source=sea_source(SCENE_PASS o,float3(0,1,0)).rgb;
    uint limit=uint(cfg.info.y);
    for(uint step_id=0u;step_id<limit;step_id++){
        uint seed=permute_bits(key+step_id);
        RayHit hit=optical_hit(SCENE_PASS o,d,far_t,false);
        SeaHit sea=sea_crossing(SCENE_PASS o,d,hit.t,submerged);
        if(step_id==0u && (sea.t>0.0f || hit.material!=0u)){
            float t=sea.t>0.0f?sea.t:hit.t;
            camera_hit=min(20000.0f,t+length(o-cfg.lo.xyz));
        }
#ifdef FILTER_PATH
        if(step_id==1u)g.hit=sea.t>0.0f?sea.t:(hit.material!=0u?hit.t:0.0f);
#endif
        if(submerged){
            float length_in_water=sea.t>0.0f?sea.t:hit.t;
            float3 trans=exp(-cfg.absorption.rgb*length_in_water);
            total+=throughput*(1.0f-trans)*water_source*float3(0.006f,0.095f,0.112f);
            throughput*=trans;
        }
        if(sea.t>0.0f){
            float3 pos=o+d*sea.t;
            float eps=max(cfg.hi.x,1.5e-6f*(max_rgb(abs(pos))+sea.t));
            float3 up=float3(0,submerged?-1.0f:1.0f,0);
            float3 n=dot(sea.n,-d)>0.0f?sea.n:up;
            throughput*=exp(-absorption*sea.t);
            float eta=submerged?1.333f:(1.0f/1.333f);
            float f=dielectric_fresnel(saturate(dot(n,-d)),eta);
            if(!submerged){
                float4 source=sea_source(SCENE_PASS pos+up*eps,n);
                water_source=source.rgb;
                total+=throughput*water_source*(0.8f*sea.foam);
                throughput*=1.0f-sea.foam;
                total+=throughput*sea_glint(SCENE_PASS reflect(d,n),sea.footprint,source.a,f);
            }
#ifdef FILTER_PATH
            if(step_id==0u){
                g.surface=true;
                g.n=n;
                g.direct=total;
                g.f0=float3(0.02f,0.02f,0.02f);
                g.roughness=0.08f;
            }
#endif
            solar_disk=false;
            // Sample the delta lobes and keep following geometry, including
            // objects outside the camera frustum and below the waterline.
            if(random_dimension(seed,9u)<f){
                d=reflect(d,n);
                if(dot(d,up)<0.0f)d.y=-d.y;
                o=pos+up*eps;
            }else{
                d=normalize(refract(d,n,eta));
                if(dot(d,up)>0.0f)d.y=-d.y;
                o=pos-up*eps;
                submerged=!submerged;
                throughput*=eta*eta;
            }
            far_t=1.e30f;
            escape=1.0f;
            continue;
        }
        if(hit.material==0u){
            float3 light=path_sky(SCENE_PASS d);
            // Only delta chains and primary rays see the solar disk directly.
            // Non-delta surfaces already sample the directional source.
            if(cfg.sun.w>0.0f && cfg.sun.y>0.0f && solar_disk){
                float radius=0.00465f;
                if(length(d-cfg.sun.xyz)<radius)light+=cfg.solar.rgb/(PI_PT*radius*radius);
            }
            total+=throughput*light*escape;
            break;
        }
        far_t=1.e30f;
        uint k=hit.material;
        throughput*=exp(-absorption*hit.t);
        float3 emission=DATA(objects,k+1u).rgb;
        float4 tint=DATA(objects,k+2u);
        float4 optics=DATA(objects,k+3u);
        float4 extinction=DATA(objects,k+4u);
        float3 n=hit.n;
        float3 albedo=DATA(objects,k).rgb;
        if(cfg.hi.y>0.0f){
            SurfaceSample surface=sample_surface(SCENE_PASS hit);
            n=dot(surface.n,-d)>0.0f?surface.n:n;
            emission*=surface.emission;
            tint.rgb*=surface.base;
            optics=surface.optics;
            albedo=surface.diffuse;
            extinction.w=surface.transmission;
        }
        total+=throughput*emission;
#ifdef FILTER_PATH
        if(step_id==0u){
            g.surface=true;
            g.n=n;
            g.motion_row=BITS(DATA(objects,k+1u).w);
            g.albedo=albedo;
            g.f0=optics.rgb;
            g.roughness=sqrt(saturate(optics.w));
            g.direct=total;
        }
#endif
        float3 at=o+d*hit.t;
        // Cancellation in o + t*d can leave an origin just behind a face
        // even at world zero. Bound the error by travel as well as position.
        float eps=max(cfg.hi.x,1.5e-6f*(max_rgb(abs(at))+hit.t));
        float3 above=at+hit.n*eps;
        escape=1.0f;
        // Smooth dielectric interface, tracking the active absorbing medium.
        if(random_dimension(seed,1u)<extinction.w){
            float eta=hit.entering!=0u?1.0f/tint.w:tint.w;
            float f=dielectric_fresnel(saturate(dot(n,-d)),eta);
            if(random_dimension(seed,2u)<f){
                d=reflect(d,n);
                o=above;
            }else{
                d=normalize(refract(d,n,eta));
                throughput*=tint.xyz*(eta*eta);
                absorption=hit.entering!=0u?extinction.xyz:float3(0,0,0);
                o=at-hit.n*eps;
            }
        }else{
            Closure m;
            m.albedo=albedo;
            m.f0=optics.rgb;
            m.alpha=optics.w;
            float spec=max_rgb(m.f0),diffuse=max_rgb(m.albedo);
            if(spec+diffuse<=0.0f)break;
            m.p_spec=spec/(spec+diffuse);
            Axes axis=axes_for(n);
            float3 v=to_ts(axis,-d);
            v.z=max(v.z,1.e-6f);
            total+=throughput*direct_sources(SCENE_PASS above,axis,m,v);
#ifdef FILTER_PATH
            if(step_id==0u)g.direct=total;
#endif
            if(max_rgb(cfg.sky.xyz)>0.0f){
                float3 l=cosine_sample(pair_at(seed,3u));
                float4 eval= evaluate_lobes(m,v,l);
                float pdf=l.z/PI_PT;
                float weight=step_id+1u==limit?1.0f:mis_weight(pdf,eval.w);
                float3 incoming=to_ws(axis,l);
                bool clear=cfg.sea.w==0.0f||(!submerged && incoming.y>=0.0f);
                if(clear && optical_hit(SCENE_PASS above,incoming,far_t,true).material==0u){
                    float3 env=throughput*path_sky(SCENE_PASS incoming)*eval.xyz*(weight/pdf);
                    total+=env;
#ifdef FILTER_PATH
                    if(step_id==0u){
                        g.environment=env;
                        g.env_diffuse=env*diffuse_fraction(m.albedo,m.f0,v,l,eval.rgb);
                    }
#endif
                }
            }
            if(step_id+1u==limit)break;
            bool glossy=random_dimension(seed,5u)<m.p_spec;
            float2 u=pair_at(seed,6u);
            if(glossy && m.alpha==0.0f){
                d=reflect(d,n);
                throughput*=schlick_pt(m.f0,v.z)/m.p_spec;
            }else{
                float3 l=glossy?reflect(-v,visible_ggx(v,m.alpha,u)):cosine_sample(u);
                if(l.z<=0.0f)break;
                float4 bsdf=evaluate_lobes(m,v,l);
                if(bsdf.w<=0.0f)break;
                escape=mis_weight(bsdf.w,l.z/PI_PT);
                solar_disk=false;
#ifdef FILTER_PATH
                if(step_id==0u)g.fraction=diffuse_fraction(m.albedo,m.f0,v,l,bsdf.rgb);
#endif
                throughput*=bsdf.xyz/bsdf.w;
                d=normalize(to_ws(axis,l));
            }
            o=above;
        }
        if(step_id>=3u){
            float probability=clamp(max_rgb(throughput),0.05f,0.95f);
            if(random_dimension(seed,8u)>=probability)break;
            throughput/=probability;
        }
    }
    return float4(total,camera_hit);
}
