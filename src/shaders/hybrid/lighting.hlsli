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
float3 hy_emitter_lobes(HySurface m,float3 v,TiEmitterRay r,bool continuation,out float3 unitLight) {
    // Independent and shared reflection rays both see the sky and mesh
    // emitters. Keep that energy in the specular reconstruction signal.
    // Virtual lights and secondary receivers still need specular NEE.
    bool visibleSource=r.endpoint.x!=~0u || (r.distance_to_light>=HY_INF && r.density>0);
    bool specular=continuation || !visibleSource || !hy_trace_specular(m);
    float3 glossy=hy_lobes(m,v,r.direction,specular,unitLight);
    float3 flux=hy_incident(r);
    unitLight*=flux;
    return glossy*flux;
}
float3 hy_evaluate(HySurface m,float3 v,TiEmitterRay r) {
    float3 unitLight;
    float3 glossy=hy_emitter_lobes(m,v,r,false,unitLight);
    return hy_clean(glossy+hy_diffuse(m)*unitLight);
}

// For a spherical source, 1 / density = 2 pi (1 - cos(theta)).
// Resolve the cap when its angular radius exceeds twice the GGX median
// slope angle atan(alpha) at normal incidence. Decide before considering
// the sampled direction. Spot falloff and occlusion must not gate this.
void hy_resample_cap(HySurface m,float3 pos,float3 v,float3 albedo,float3 draw,uint seed,
                     inout TiEmitterRay r,inout float3 light,inout float3 rgb,inout float weight) {
#if !TI_DIRECTIONAL_ANALYTICS && !TI_DISTANT
    float a=max(0.002f,m.rough*m.rough),a2=a*a;
    [branch]if(r.direct_only && (4*HY_PI*a2)*r.density<1+a2){
        uint key=uint(draw.x)-1u;
        uint kind=TI_LOAD(emitters,ti_emitter_at(key,0)).w==2?2u:1u;
        // Use a separate domain so path continuation keeps its random dimensions.
        uint coin=hy_hash(seed^0x7919a99du);
        // The unit-albedo term is a separate output even for dark materials.
        float chosen=ti_luma(rgb+light),sum=chosen;
        // Four uniform marginal draws on the same light. Rotate opposite
        // ways in radial area and azimuth, then trace just the selected ray.
        [loop]for(uint i=1u;i<4u;i++){
            float2 u=frac(draw.yz+float(i)*float2(0.25f,0.75f));
            TiEmitterRay candidate=ti_light_ray(key,kind,pos,u-0.5f);
            float3 diffuse;
            float3 value=hy_emitter_lobes(m,v,candidate,true,diffuse);
            value+=albedo*diffuse;
            float score=ti_luma(value+diffuse);
            sum+=score;
            if(hy_next(coin)*sum<score){
                chosen=score;
                r=candidate;
                rgb=value;
                light=diffuse;
            }
        }
        // Include zero-contribution draws in the mean. The same correction
        // applies to the returned radiance and the irradiance cache record.
        if(chosen>0)weight*=0.25f*(sum/chosen);
    }
#endif
}

// Split only the diffuse term of the same light sample and visibility
// test. Emission and the angle-dependent specular response stay local.
float3 hy_sample_light(HySurface m,float3 pos,float3 v,uint2 id,inout uint seed,bool knownDiffuse,
                       out float3 irradiance,bool reflectedConnection=false,bool traceEmitters=false,
                       bool reflectedReceiver=false) {
    irradiance=0;
    float3 albedo=knownDiffuse?0:hy_diffuse(m);
    float3 c=0;
    if(any(HY_RADIANCE>0)) {
        float3 d=hy_sun_direction(hy_draw(seed));
        float3 light;
        float3 glossy=hy_lobes(m,v,d,true,light);
        float3 rgb=HY_RADIANCE*(glossy+albedo*light);
        if(any(rgb>0)){
            TiEmitterRay sun=(TiEmitterRay)0;
            sun.direction=d; sun.distance_to_light=HY_INF; sun.endpoint=~0u;
            float visibility=hy_visible(pos,m.g,id,sun);
            c+=rgb*visibility;
            irradiance+=HY_RADIANCE*light*visibility;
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
#if HY_OPTICS && HY_LOCAL_SAMPLES
        if(reflectedReceiver)draw=hy_optical_light(pos,draw,seed);
#endif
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
        // The static power table alone can starve local fixtures in the
        // presence of large luminous meshes. Mix it with a uniform draw
        // over the analytic prefix. Both draws can choose the same light.
        float2 choice=hy_draw(seed);
        uint key;
        uint count=settings.region.z, fixtures=settings.features.w;
        if(traceEmitters) {
            // The continuation samples mesh emission and the environment.
            // Analytic lights have no intersectable surface.
            if(fixtures==0u)return hy_clean(c);
            // Stratify the analytic prefix and reuse the two-light spatial
            // proxy. Sample one candidate, not one shadow per candidate.
            uint n=min(fixtures,max(1u,settings.features.x));
            float stride=float(fixtures)/float(n);
            uint coin=hy_hash(seed^0xdd7f0123u);
            uint pick=0u;
            float total=0,chosen=0;
            [loop]for(uint i=0u;i<n;++i) {
                uint k=min(uint((float(i)+choice.y)*stride),fixtures-1u);
                float score=ti_pair_score(k,pos,m.n);
                total+=score;
                if(hy_next(coin)*total<score) {
                    pick=k;
                    chosen=score;
                }
            }
            // Retain the same defensive uniform component as the direct
            // two-light selector, including when the proxy misses a light.
            if(total<=0 || choice.x<0.05f) {
                uint i=min(uint(hy_next(coin)*float(n)),n-1u);
                pick=min(uint((float(i)+choice.y)*stride),fixtures-1u);
                chosen=ti_pair_score(pick,pos,m.n);
            }
            key=pick;
            weight=total>0?stride/(0.05f/float(n)+0.95f*(chosen/total)):float(fixtures);
        }else if(count>2u && fixtures>0u && fixtures<count) {
            if(choice.x<0.5f)key=min(uint(choice.y*float(fixtures)),fixtures-1u);
            else key=ti_static_draw(light_distribution,count,choice.y,weight);
            float mass=ti_static_mass(light_distribution,count,key);
            weight=2/(mass+(key<fixtures?rcp(float(fixtures)):0));
        }else key=ti_light_select(pos,m.n,choice,weight);
        float4 draw=float4(float(key+1),hy_draw(seed),weight);
        TiEmitterRay r=ti_replay(draw,pos);
#endif
        float3 light;
        float3 glossy=hy_emitter_lobes(m,v,r,!reflectedConnection,light);
        float3 rgb=glossy+albedo*light;
        hy_resample_cap(m,pos,v,albedo,draw.xyz,seed,r,light,rgb,weight);
        if(any(rgb>0)){
            float visibility=weight*hy_visible(pos,m.g,id,r);
            c+=rgb*visibility;
            irradiance+=light*visibility;
        }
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
#if !TI_RESOLVE_AT_MATERIAL
    ti_resolve_geometry(h,d,true);
#endif
    return true;
}
#endif
