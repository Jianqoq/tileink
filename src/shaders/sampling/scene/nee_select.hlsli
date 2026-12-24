// With just two sources evaluate their receiver-local importance exactly.
// Retain a defensive mass for grazing and two-sided surfaces.
float ti_pair_score(uint key,float3 pos,float3 n){
    float2 flux=TI_LOAD(light_distribution,ti_power_at(key)).xy;
    float score=flux.y;
#if !TI_DISTANT
    if(flux.x>0.0f){
        uint kind=uint(TI_LOAD(emitters,ti_emitter_at(key,0)).w);
        float3 delta=TI_LOAD(emitters,ti_emitter_at(key,1)).xyz-pos;
        float3 extent=0;
        if(kind>=3u){
            float3 e=TI_LOAD(emitters,ti_emitter_at(key,2)).xyz;
            float3 f=TI_LOAD(emitters,ti_emitter_at(key,3)).xyz;
            extent=0.5f*(abs(e)+abs(f));
            if(kind>=4u)delta+=(e+f)/6.0f;
        }
        float d=length(delta),radius=length(extent);
        float cosine=d>radius?saturate((dot(n,delta)+radius)/max(d-radius,1e-12f)):1.0f;
        float factor=any(n!=0)?cosine:1.0f;
        if(kind>=2u){
            TiEmitterRay ray=ti_light_ray(key,kind,pos,0,false);
            if(kind==2u)factor*=ray.cone;
            else if(ray.distance_to_light<=0.0f)factor=0.0f;
        }
        score=flux.x*factor/(12.56637061f*max(max(d*d,radius*radius),1e-10f));
    }else
#endif
    if(score>0.0f){
#if TI_ORDERED_MATH
        if(any(n!=0) && TI_LOAD(emitters,ti_emitter_at(key,0)).w==0.0f)score*=saturate(ti_rg_incidence(n,-TI_LOAD(emitters,ti_emitter_at(key,1)).xyz));
#else
        if(any(n!=0) && TI_LOAD(emitters,ti_emitter_at(key,0)).w==0.0f)score*=saturate(dot(n,-TI_LOAD(emitters,ti_emitter_at(key,1)).xyz));
#endif
    }
    return score;
}

float ti_pair_probability(float3 pos,float3 n){
    float a=ti_pair_score(0,pos,n),b=ti_pair_score(1,pos,n);
    return a+b>0?a/(a+b):0.5f;
}
uint ti_select_source(float3 pos,float3 n,float2 u,out float weight){
#if TI_NEE_FEEDBACK
    return ti_at_draw(u,weight);
#else
    if(settings.region.z<=1u){weight=1;return 0;}
    if(settings.region.z==2u){
        float a=ti_pair_probability(pos,n);
        uint key=uint(u.y>=(u.x<0.05f?0.5f:a));
        weight=rcp(0.025f+0.95f*(key==0?a:1-a));
        return key;
    }
    return ti_static_draw(light_distribution,settings.region.z,u.y,weight);
#endif
}
#if TI_INTEGRATE
float ti_source_mass(uint key,float3 pos,float3 n){
#if TI_SINGLE_LIGHT
    return 1;
#else
    if(TI_RAW(17).x==0u||settings.region.z<=1u)return 1;
#if TI_NEE_FEEDBACK
    return ti_at_mass(key);
#else
    if(settings.region.z==2u){
        float a=ti_pair_probability(pos,n);
        return 0.025f+0.95f*(key==0?a:1-a);
    }
    return ti_static_mass(light_distribution,settings.region.z,key);
#endif
#endif
}
#endif
