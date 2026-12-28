#if !HY_SOFTWARE && (TI_POINT_CUTOUTS || TI_BLOCK_CUTOUTS)
// All non-opaque candidates have binary coverage in this layout. Move a
// few position ULPs to the outgoing side so opaque traversal can stay opaque.
float3 hy_start(float3 p,float3 n,float3 d){
    float x=4.76837158203125e-7f*dot(abs(n),max(1,abs(p)));
    return p+(dot(n,d)<0?-x:x)*n;
}
#endif

// A first-accepted shadow hit is sufficient for binary visibility but
// not for penumbra sizing. Candidate order is unspecified. Keep the closest
// contributing blocker independently of the product of alpha layers.
struct HyShadow { float visible; float distance; };
#if HY_SOFTWARE
HyShadow hy_shadow(float3 position,float3 direction,uint2 from,float3 geom) {
    HyTrace r=hy_walk(position,direction,0,HY_INF,settings.layout_info.z,from,~0u,~0u,0,true,false,true);
    HyShadow h; h.visible=r.tr; h.distance=r.blocker;
    return h;
}
#elif TI_POINT_CUTOUTS
HyShadow hy_shadow(float3 position,float3 direction,uint2 from,float3 geom) {
    HyShadow h;
    h.visible=1; h.distance=HY_INF;
    RayDesc ray;
    ray.Origin=hy_start(position,geom,direction); ray.Direction=direction; ray.TMin=0; ray.TMax=HY_INF;
    TI_RAY_QUERY(RAY_FLAG_NONE) q;
    q.TraceRayInline(scene_as,0u,settings.layout_info.z,ray);
    while(q.Proceed()){
        if(q.CandidateType()!=CANDIDATE_NON_OPAQUE_TRIANGLE)continue;
        uint2 id=uint2(TI_CANDIDATE_OBJECT(q),TI_CANDIDATE_TRIANGLE(q));
        if(ti_coverage(id.x,id.y,q.CandidateTriangleBarycentrics(),true)>0.0f)q.CommitNonOpaqueTriangleHit();
    }
    if(q.CommittedStatus()==COMMITTED_TRIANGLE_HIT){h.distance=q.CommittedRayT();h.visible=0;}
    return h;
}
#else
HyShadow hy_shadow(float3 position,float3 direction,uint2 from,float3 geom) {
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
        if(t<=0 || ti_self(id,uv,from,direction*t,position,~0u,0,0,geom))continue;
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

float hy_visible(float3 pos,float3 normal,uint2 from,TiEmitterRay light) {
#if !HY_SOFTWARE && (TI_POINT_CUTOUTS || TI_BLOCK_CUTOUTS)
    RayDesc ray;
    ray.Origin=hy_start(pos,normal,light.direction);
    ray.Direction=light.direction;
    if(light.distance_to_light<HY_INF)
        ray.Direction+=(pos-ray.Origin)/light.distance_to_light;
    ray.TMin=0;ray.TMax=light.distance_to_light;
    TI_RAY_QUERY(RAY_FLAG_ACCEPT_FIRST_HIT_AND_END_SEARCH) q;
    q.TraceRayInline(scene_as,light.endpoint.x==~0u?RAY_FLAG_NONE:RAY_FLAG_FORCE_NON_OPAQUE,settings.layout_info.z,ray);
    while(q.Proceed()){
        if(q.CandidateType()!=CANDIDATE_NON_OPAQUE_TRIANGLE)continue;
        uint2 id=uint2(TI_CANDIDATE_OBJECT(q),TI_CANDIDATE_TRIANGLE(q));
        if(all(id==light.endpoint))continue;
        if(ti_coverage(id.x,id.y,q.CandidateTriangleBarycentrics(),true)>0.0f)q.CommitNonOpaqueTriangleHit();
    }
    return q.CommittedStatus()==COMMITTED_NOTHING?1:0;
#else
    return ti_light_visibility(pos,from,light,normal);
#endif
}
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
    // Independent and shared reflection rays both see the sky and mesh
    // emitters. Keep that energy in the specular reconstruction signal.
    // Virtual lights and secondary receivers still need specular NEE.
    bool visibleSource=r.endpoint.x!=~0u || (r.distance_to_light>=HY_INF && r.density>0);
    bool specular=continuation || !visibleSource || !hy_trace_specular(m);
    return hy_clean(hy_response(m,v,r.direction,specular)*hy_incident(r));
}
float3 hy_one_light(HySurface m,float3 pos,float3 v,uint2 id,inout uint seed,bool knownDiffuse=false) {
    float3 c=0;
    if(any(HY_RADIANCE>0)) {
        float3 d=hy_sun_direction(hy_draw(seed));
        float3 rgb=HY_RADIANCE*hy_response(m,v,d);
        if(any(rgb>0)){
            TiEmitterRay sun=(TiEmitterRay)0;
            sun.direction=d; sun.distance_to_light=HY_INF; sun.endpoint=~0u;
            c+=rgb*hy_visible(pos,m.g,id,sun);
        }
    }
    if(settings.region.z>0u) {
#if HY_SAMPLES
        // Use a fresh random dimension, independent of both the incoming
        // direction and the primary reservoir. Keep later dimensions fixed.
        uint2 q=hy_sample_coord(hy_hash(seed+0x9e3779b9u));
        seed+=4u*0x9e3779b9u;
        q.x=(q.x&~7u)+dot(uint3(m.n>0),uint3(1u,2u,4u));
        float4 draw=TI_LOAD(hy_proposals,q+uint2(0,3u*HY_POOL_SIDE));
        float weight=draw.w;
        TiEmitterRay r;
        if(draw.x<0) {
            q=uint2(draw.yz);
            r=hy_sample_sky(TI_LOAD(hy_proposals,q+uint2(0,HY_POOL_SIDE)),
                            TI_LOAD(hy_proposals,q+uint2(0,2u*HY_POOL_SIDE)).xyz);
        } else {
            r=ti_replay(draw,pos);
        }
#else
        float weight;
        uint key=ti_light_select(pos,m.n,hy_draw(seed),weight);
        float4 sample_data=float4(float(key+1),hy_draw(seed),weight);
        TiEmitterRay r=ti_replay(sample_data,pos);
#endif
        if(knownDiffuse)m.color=0;
        float3 rgb=hy_evaluate(m,v,r,true);
        if(any(rgb>0))c+=rgb*weight*hy_visible(pos,m.g,id,r);
    }
    return hy_clean(c);
}
#if HY_PROBE || HY_OPTICS
bool hy_closest(float3 pos,float3 d,uint2 id,float3 geom,out TiHit h) {
#if !HY_SOFTWARE && (TI_POINT_CUTOUTS || TI_BLOCK_CUTOUTS)
    pos=hy_start(pos,geom,d);
    id=~0u;
#endif
    if(!ti_trace_from(pos,d,0,HY_INF,8u,id,~0u,h,geom))return false;
    ti_resolve_geometry(h,d,true);
    return true;
}
#endif
