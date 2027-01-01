// The BVH leaf proxy and the final draw share the same cone and panel geometry.
struct TiEmitterRay {
    float3 direction;
    float distance_to_light;
    float density;
    bool direct_only;
    float cone;
    uint2 endpoint;
    float3 emission;
};
void ti_mesh_endpoint(uint key,float2 bary,inout TiEmitterRay r){
    float4 source=TI_LOAD(emitters,ti_emitter_at(key,4));
    r.endpoint=uint2(source.yz);
    r.emission*=ti_coverage(r.endpoint.x,r.endpoint.y,bary,false);
#if TI_INTEGRATE
    r.emission*=ti_emitter_modulation(source,bary);
#endif
}
#if TI_HIT_QUEUE && TI_SKY_QUADS && !TI_CDF_TREE && defined(__spirv__)
#define TI_SKY_SUFFIX 1
#endif
TiEmitterRay ti_light_ray(uint key,uint kind,float3 position,float2 uv,bool evaluate=true,bool estimate=false,
                          bool triangle_only=false){
    TiEmitterRay r=(TiEmitterRay)0;
    r.endpoint=uint2(~0u,~0u);
    r.emission=TI_LOAD(emitters,ti_emitter_at(key,0)).xyz;
    float4 a=TI_LOAD(emitters,ti_emitter_at(key,1));
    // The hit queue always routes the sky patch suffix through
    // ti_environment_draw. Its rays never use the panorama CDF here.
#if !TI_SKY_SUFFIX
    if(!triangle_only && kind==6u){
        ti_sky_sample(uv+0.5f,r.direction,r.emission,r.density);
        r.distance_to_light=3.402823466e38f;
        r.cone=1.0f;
        return r;
    }
#endif
#if !TI_DISTANT
    if(!triangle_only && kind==0u)
#endif
    {
        r.direction=-a.xyz;
        r.distance_to_light=3.402823466e38f;
        r.cone=1.0f;
        return r;
    }
#if !TI_DISTANT
    float4 b=TI_LOAD(emitters,ti_emitter_at(key,2));
    float3 delta=a.xyz-position;
    float3 area_vector=0;
    if(triangle_only || kind>=3u){
        float4 edge=TI_LOAD(emitters,ti_emitter_at(key,3));
        float3 edge_v=edge.xyz;
        area_vector=cross(b.xyz,edge_v);
        if(!triangle_only && kind==3u)delta+=b.xyz*uv.x+edge_v*uv.y;
        else{
            float2 unit=uv+0.5f;
            float t=sqrt(unit.x);
            float2 bary=t*float2(1.0f-unit.y,unit.y);
            delta+=b.xyz*(bary.x-1.0f/3.0f)+edge_v*(bary.y-1.0f/3.0f);
            area_vector*=0.5f;
            if(estimate){
                // Before selection these two lanes hold barycentrics. Resolve
                // the real endpoint before exposing the ray to visibility.
                r.endpoint=asuint(bary);
                r.emission*=max(0.015625f,edge.w);
            }else if(evaluate)ti_mesh_endpoint(key,bary,r);
        }
    }
    float r2=dot(delta,delta);
    if(!(r2>0.0f && isfinite(r2)))return r;
    r.distance_to_light=sqrt(r2);
    r.direction=delta/r.distance_to_light;
    r.cone=1.0f;
#if !TI_DIRECTIONAL_ANALYTICS
    float3 shape=TI_LOAD(emitters,ti_emitter_at(key,3)).xyz;
    if(!triangle_only && (kind==1u || kind==2u)){
        float radius=shape.x;
        if(radius>0){
            // Sample the visible spherical cap in solid angle. Evaluate the
            // tiny difference 1-cos(thetaMax) without cancellation, even for
            // a millimetre-scale fixture viewed from across a street.
            float radius2=radius*radius;
            if(r2<=radius2){r.distance_to_light=0;return r;}
            float ratio=radius2/r2;
            float cap=ratio/(1+sqrt(saturate(1-ratio)));
            float2 xi=saturate(uv+0.5f);
            float h=cap*xi.x, cosTheta=1-h, sin2=h*(2-h);
            float3 w=r.direction;
            float3 axis=abs(w.z)<0.9f?float3(0,0,1):float3(0,1,0);
            float3 u=normalize(cross(axis,w));
            float s,c;
            sincos(6.28318530718f*xi.y,s,c);
            r.direction=cosTheta*w+sqrt(sin2)*(c*u+s*cross(w,u));
            // Near intersection. Do not send the visibility ray through
            // the source to its center, where a housing could occlude it.
            float chord=sqrt(max(0.0f,radius2-r2*sin2));
            r.distance_to_light=(r2-radius2)/(sqrt(r2)*cosTheta+chord);
            r.emission/=3.14159265359f*radius2;
            r.density=rcp(6.28318530718f*cap);
            r.direct_only=true;
            if(!isfinite(r.density))r.distance_to_light=0;
        }
    }
    if(!triangle_only && kind==2u){
        float x=dot(-r.direction,b.xyz)-b.w;
        float ramp=saturate(x/(shape.y>0?shape.y:a.w-b.w));
        r.cone=shape.y>0?max(shape.z,ramp*ramp*(3-2*ramp)):ramp*ramp;
    }else
#endif
    if(triangle_only || kind>=3u){
        float projected=dot(area_vector,-r.direction);
        if(kind==5u)projected=abs(projected);
        r.density=projected>0.0f ? r2/projected : 0.0f;
        if(!(r.density>0.0f && isfinite(r.density)))r.distance_to_light=0.0f;
    }
    return r;
#endif
}
#if TI_SURFACE_OFFSET
// With a separated origin, opaque triangles can terminate shadow rays
// in hardware. Mesh lights still expose the destination primitive.
#if TI_THIN_DIRECT
float ti_surface_visibility(TiHit hit,TiEmitterRay light,out uint blocker){
    blocker=~0u;
#else
float ti_surface_visibility(TiHit hit,TiEmitterRay light){
#endif
    if(settings.layout_info.z==0u)return 1.0f;
    float offset=dot(hit.normal,light.direction)<0?-hit.normal_offset:hit.normal_offset;
    bool mesh=light.endpoint.x!=~0u;
    RayDesc ray;
    ray.Origin=hit.position+hit.normal*offset;
    ray.Direction=light.direction;
    // Keep a finite connection aimed at exactly the sampled point.
    // A percentage trim would erase nearby occluders on long rays.
    if(light.distance_to_light<3.402823466e38f)
        ray.Direction+=(hit.position-ray.Origin)/light.distance_to_light;
    ray.TMin=0;
    ray.TMax=light.distance_to_light;
#if TI_POINT_CUTOUTS
    TI_RAY_QUERY(RAY_FLAG_ACCEPT_FIRST_HIT_AND_END_SEARCH) q;
#else
    TI_RAY_QUERY(RAY_FLAG_SKIP_PROCEDURAL_PRIMITIVES | RAY_FLAG_ACCEPT_FIRST_HIT_AND_END_SEARCH) q;
#endif
#ifdef TI_DIRECT_MASK
    const uint directMask=TI_DIRECT_MASK;
#else
    const uint directMask=255u;
#endif
    q.TraceRayInline(scene_as,mesh?RAY_FLAG_FORCE_NON_OPAQUE:RAY_FLAG_NONE,directMask,ray);
    while(q.Proceed()){
#if TI_POINT_CUTOUTS
        if(q.CandidateType()!=CANDIDATE_NON_OPAQUE_TRIANGLE)continue;
#endif
        uint2 id=uint2(TI_CANDIDATE_OBJECT(q),TI_CANDIDATE_TRIANGLE(q));
        if(all(id==light.endpoint))continue;
        if(ti_coverage(id.x,id.y,q.CandidateTriangleBarycentrics(),true)>0.0f)
            q.CommitNonOpaqueTriangleHit();
    }
    if(q.CommittedStatus()==COMMITTED_NOTHING)return 1.0f;
#if TI_THIN_DIRECT
    blocker=TI_COMMITTED_OBJECT(q);
#endif
    return 0.0f;
}
#if TI_THIN_DIRECT
float ti_surface_visibility(TiHit hit,TiEmitterRay light){
    uint blocker;
    return ti_surface_visibility(hit,light,blocker);
}
#endif
#endif
float ti_light_visibility(float3 position, uint2 face, TiEmitterRay r,float3 departure=0){
    uint mask=settings.layout_info.z;
    if(mask==0u)return 1.0f;
    return ti_transmittance(position,r.direction,0.0f,r.distance_to_light,face,r.endpoint,mask,departure,false,true);
}
float2 ti_light_random(uint2 p,uint domain,uint index){
    uint4 opt=settings.options;
    TiAddress addr=ti_address(opt.x,p,settings.region.w,opt.y,domain,0u,0u,opt.z);
    return ti_draw(addr,index,false TI_STBN_USE).xy;
}
