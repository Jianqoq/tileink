// Incident light for both next-event sampling and continuation rays.
float3 path_sky(SCENE_ARGS float3 d){
    return cfg.sky.w>0.0f?environment_at(environment_map,d)*cfg.sky.rgb:cfg.sky.rgb;
}
struct SeaHit {float t; float3 n; float foam; float footprint;};
SeaHit sea_crossing(SCENE_ARGS float3 o,float3 d,float limit,bool submerged){
    SeaHit h;
    h.t=0.0f;h.n=float3(0,1,0);h.foam=0.0f;h.footprint=0.0f;
    float cosine=submerged?d.y:-d.y;
    if(cfg.sea.w==0.0f||cosine<=1.e-6f)return h;
    float mean_t=(cfg.sea.x-o.y)/d.y;
    if((mean_t-limit)*cosine>max(1.0f,cfg.sea.z*0.35f))return h;
    float width=max(0.0f,mean_t)/(cfg.extent.y*sqrt(max(cosine,0.004f)));
    float amplitude=smoothstep(0.004f,0.045f,cosine);
    float t=max(0.0f,mean_t);
    if(amplitude>0.0f && width<5.0f){
        for(int j=0;j<5;j++){
            float2 p=o.xz+d.xz*t;
            float height=wave_band(wave_map,p,0).x+wave_band(wave_map,p,1).x;
            t=max(0.0f,t-0.6f*(t-mean_t-height*amplitude/d.y));
        }
    }
    if(t<=cfg.hi.x||t>=limit)return h;
    float4 field=wave_at(wave_map,o.xz+d.xz*t,width);
    float3 n=normalize(float3(-field.y,1.0f,-field.z));
    n=normalize(MIX(float3(0,1,0),n,amplitude));
    h.t=t;
    h.n=submerged?-n:n;
    h.foam=(1.0f-smoothstep(0.13f,0.54f,field.w))*amplitude;
    h.footprint=width;
    return h;
}
// Water absorbs along the refracted segment, up to the first actual
// geometric hit. A constant single-scattering source models deep water.
float4 sea_source(SCENE_ARGS float3 pos,float3 n){
    float3 fill=path_sky(SCENE_PASS float3(0,1,0));
    float nl=0.0f;
    if(cfg.sun.y>0.0f && cfg.sun.w>0.0f && optical_hit(SCENE_PASS pos,cfg.sun.xyz,1.e30f,true).material==0u)
        nl=saturate(dot(n,cfg.sun.xyz));
    return float4(fill+cfg.solar.rgb*(nl/PI_PT),nl);
}
// Evaluate the sun at the crossing. A sampled mirror direction hitting
// the tiny solar disk after a diffuse bounce has extreme variance.
// Integrate a normalized angular lobe over unresolved wave slopes, as
// in the viewport, and keep the continuation ray for the rest of the sky.
float3 sea_glint(SCENE_ARGS float3 reflection,float footprint,float nl,float fresnel){
    float width=0.045f+0.10f*smoothstep(0.025f,0.6f,footprint);
    float variance=width*width;
    float delta=1.0f-saturate(dot(reflection,cfg.sun.xyz));
    float density=exp(-delta/variance)/(2.0f*PI_PT*variance);
    return cfg.solar.rgb*(fresnel*nl*density);
}
