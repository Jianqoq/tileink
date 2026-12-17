#if TI_OPTICAL
// Optical flow is measured in the previous jittered film. A planar mirror
// has an exact virtual target. For curved glass use a locally parallel
// interface and the refracted virtual depth (a first-order approximation).
float3 ti_prior_point(TiHit hit){
    if(TI_RAW(12).y==0)return hit.position;
    return mul(ti_old_model(hit.obj),float4(ti_object_local(hit,TI_RAW(12).z),1));
}
float2 ti_virtual_motion(uint2 p,TiHit primary,TiHit target,float3 view,float3 n,
                         float eta,float travel,bool through){
    if(TI_RAW(12).x==0)return 1e8f;
    float3 plane=ti_prior_point(primary);
    float3 prior_hit=ti_prior_point(target);
    float3 anchor;
    if(through){
        float3 relative=(prior_hit-plane)-(target.position-primary.position);
        anchor=plane-view*(travel*eta)+relative;
    }else anchor=prior_hit-2*n*dot(n,prior_hit-plane);
    float4x4 vp=float4x4(asfloat(TI_RAW(13)),asfloat(TI_RAW(14)),asfloat(TI_RAW(15)),asfloat(TI_RAW(16)));
    float4 clip=mul(vp,float4(anchor,1));
    if(!(clip.w>0 && clip.z>=0 && clip.z<=clip.w))return 1e8f;
    float2 uv=(clip.xy/clip.w*float2(0.5f,-0.5f)+0.5f)*settings.region.xy;
    if(any(uv<0)||any(uv>=settings.region.xy))return 1e8f;
    float4 old=TI_LOAD(prior_secondary,uint2(uv)+uint2(0,settings.region.y));
    if(old.x!=float(primary.obj+1u) || (through?old.z:old.y)!=float(target.obj+1u))return 1e8f;
    return uv-(float2(p)+0.5f);
}
float2 ti_track_lobe(uint2 p,TiHit hit,TiLobes l,float3 view,bool through,
                     out float distance,out float identity){
    distance=65504;
    identity=0;
    float eta=l.thin!=0u?1:l.eta;
    float3 d=through?refract(-view,l.n,eta):reflect(-view,l.n);
    if((through?-1:1)*dot(d,hit.normal)<=0)return 1e8f;
    TiHit guide;
    if(!ti_closest_from(ti_depart(hit,through,l.thin==0u),d,0,65504,255u,
                        uint2(hit.obj,hit.prim),guide))return 1e8f;
    distance=guide.t;
    if(through && l.thin==0u && guide.obj==hit.obj){
        // Follow the exit instead of locking the history to the back wall.
        float3 exit_ray=refract(d,faceforward(guide.normal,d,guide.normal),rcp(eta));
        TiHit behind;
        if(dot(exit_ray,exit_ray)==0 || !ti_closest_from(ti_depart(guide,true,true),
            exit_ray,0,65504,255u,uint2(guide.obj,guide.prim),behind)){
            distance=65504;
            return 1e8f;
        }
        distance=min(65504.0f,distance+behind.t);
        guide=behind;
    }
    identity=float(guide.obj+1u);
    return ti_virtual_motion(p,hit,guide,view,l.n,eta,distance,through);
}
void ti_secondary(uint2 p,TiHit hit,TiLobes l,float3 view,bool glass,inout TiSignals g){
    float a,b=65504,reflected,transmitted=0;
    float2 r=ti_track_lobe(p,hit,l,view,false,a,reflected);
    float2 t=1e8f;
    if(glass)t=ti_track_lobe(p,hit,l,view,true,b,transmitted);
    bool refracted=glass && b<65504 && ti_interface_f(l,saturate(dot(view,l.n)))<0.5f;
    g.motion=refracted?t:r;
    g.specular_distance=refracted?b:a;
    secondary_out[p]=float4(r,t);
    secondary_out[p+uint2(0,settings.region.y)]=float4(float(hit.obj+1u),reflected,transmitted,g.specular_distance);
}
#endif
