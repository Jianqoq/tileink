// A first-accepted shadow hit is sufficient for binary visibility but
// not for penumbra sizing. Candidate order is unspecified. Keep the closest
// contributing blocker independently of the product of alpha layers.
struct HyShadow { float visible; float distance; };
#if HY_SOFTWARE
HyShadow hy_shadow(float3 position,float3 direction,uint2 from) {
    HyTrace r=hy_walk(position,direction,0,HY_INF,settings.layout_info.z,from,~0u,~0u,0,true,false,true);
    HyShadow h; h.visible=r.tr; h.distance=r.blocker;
    return h;
}
#else
HyShadow hy_shadow(float3 position,float3 direction,uint2 from) {
    HyShadow h;
    h.visible=1; h.distance=HY_INF;
    RayDesc ray;
    ray.Origin=position; ray.Direction=direction; ray.TMin=0; ray.TMax=HY_INF;
    TI_RAY_QUERY(RAY_FLAG_FORCE_NON_OPAQUE) q;
    q.TraceRayInline(scene_as,0u,settings.layout_info.z,ray);
    while(q.Proceed()) {
        if(q.CandidateType()!=CANDIDATE_NON_OPAQUE_TRIANGLE)continue;
        uint2 id=uint2(TI_CANDIDATE_OBJECT(q),TI_CANDIDATE_TRIANGLE(q));
        float t=q.CandidateTriangleRayT();
        float2 uv=q.CandidateTriangleBarycentrics();
        if(t<=0 || ti_self(id,uv,from,direction*t,position,~0u,0,0))continue;
        float alpha=saturate(ti_coverage(id.x,id.y,uv,false));
        if(alpha>0) {
            // Once a solid blocker exists, only a nearer solid hit can
            // change its penumbra. Transparent-only rays keep their first hit.
            if(alpha==1 && h.visible>0) h.distance=t;
            else if(h.visible>0 || alpha==1) h.distance=min(h.distance,t);
            h.visible*=1-alpha;
        }
    }
    return h;
}
#endif

float3 hy_sky(float3 d) {
    float3 rgb=0;
    uint2 size=settings.sky_extent.xy;
    if(all(size>0)) {
        float3 dir=ti_sky_rotate(d,-settings.sky_rotation.xyz);
        float2 uv=float2(frac(atan2(dir.z,dir.x)/(2*HY_PI)),acos(clamp(dir.y,-1,1))/HY_PI);
        rgb=TI_LOAD(sky,min(size-1u,uint2(uv*size))).rgb;
    }
#if TI_POINT_PROGRAM
    rgb=ti_program_sky(d,rgb);
#endif
    return hy_clean(rgb);
}

float3 hy_incident(TiEmitterRay r) {
    if(!(r.distance_to_light>0))return 0;
    // Conditional solid-angle PDF accounts for the sampled area and
    // foreshortening. Only delta point and spot intensities need 1/r^2.
    float factor=r.density>0?rcp(r.density):
        (r.distance_to_light>=HY_INF?1:rcp(max(1e-20f,r.distance_to_light*r.distance_to_light)));
    return hy_clean(r.emission*(r.cone*factor));
}
float3 hy_evaluate(HySurface m,float3 v,TiEmitterRay r,bool continuation=false) {
    // The reflection ray already sees emitter triangles and the sky.
    // Discrete lights and lights with a virtual shape still need NEE.
    bool visibleSource=r.endpoint.x!=~0u || (r.distance_to_light>=HY_INF && r.density>0);
    bool specular=continuation || !visibleSource || !hy_trace_specular(m);
    return hy_clean(hy_response(m,v,r.direction,specular)*hy_incident(r));
}
float3 hy_one_light(HySurface m,float3 pos,float3 v,uint2 id,inout uint seed) {
    float3 c=0;
    if(any(HY_RADIANCE>0)) {
        float3 d=hy_sun_direction(hy_draw(seed));
        float3 rgb=HY_RADIANCE*hy_response(m,v,d);
        if(any(rgb>0))c+=rgb*ti_transmittance(pos,d,0,HY_INF,id,~0u,settings.layout_info.z,0,false,true);
    }
    if(settings.region.z>0u) {
        float weight;
        uint key=ti_light_select(pos,m.n,hy_draw(seed),weight);
        float4 sample_data=float4(float(key+1),hy_draw(seed),weight);
        TiEmitterRay r=ti_replay(sample_data,pos);
        float3 rgb=hy_evaluate(m,v,r,true);
        if(any(rgb>0))c+=rgb*weight*ti_light_visibility(pos,id,r);
    }
    return hy_clean(c);
}
