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
#if HY_SHEET_GUIDES
// A parallel dielectric sheet leaves a straight transmitted connection.
// Evaluate Fresnel and tint at the shadow hit (PBRT and Mitsuba, D57, D59).
float3 hy_sheet_weight(HySurface pane,float3 direction) {
    float cosT;
    float f=ti_glass_fresnel(saturate(abs(dot(pane.n,direction))),rcp(pane.eta),cosT);
    return pane.color*((1-f)/(1+f));
}
float3 ti_shadow_sheet_filter(uint2 id,float2 uv,float3 position,float3 direction,float distance) {
    float alpha=saturate(ti_coverage(id.x,id.y,uv,false));
    if(alpha<=0)return 1;
    TiHit hit=(TiHit)0;
    hit.obj=id.x; hit.prim=id.y; hit.uv=uv; hit.position=position; hit.t=distance;
#if !TI_RESOLVE_AT_MATERIAL
    ti_resolve_geometry(hit,direction,true);
#endif
    HySurface pane=hy_decode(hit,-direction,false,0.f);
    if(pane.live<=0 || pane.transmit!=1 || pane.metal!=0 || pane.rough>=0.08f || (pane.boundary&6u)!=0u)
        return 1-alpha;
    return lerp(1,hy_sheet_weight(pane,direction),alpha);
}
#endif
float3 hy_sample_visibility(float3 pos,float3 normal,uint2 from,TiEmitterRay light,bool throughSheets) {
#if HY_SHEET_GUIDES
    if(throughSheets){
        TiShadowSheet path=ti_shadow_sheet(true);
        float visibility=ti_trace_transmittance(pos,light.direction,0.f,light.distance_to_light,
                                                from,light.endpoint,settings.layout_info.z,normal,false,true,path);
        return visibility*path.tint;
    }
#endif
    return hy_visible(pos,normal,from,light);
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
    // The smooth branch in hy_micro is a delta. A delta light has no
    // solid-angle footprint to integrate against it (D79). The GGX
    // numerical floor would turn point lights into bright disks.
    bool specular=(!hy_delta(m) || r.density>0) &&
                  (continuation || !visibleSource || !hy_trace_specular(m));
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

// Shadow terminator for convex smooth triangles (D85). Project onto
// each posed vertex tangent plane, then blend the displacement as in
// Phong tessellation. Keep normal maps separate from true curvature.
float3 hy_terminator(inout HySurface m,uint2 id,float2 uv,float3 l) {
    [branch]if(m.back>0 || m.transmit>0 || dot(m.n,l)<=0 || dot(m.g,l)>=0)return 0;
    float4 info=ti_table(objects,1u+id.x*5u);
    uint slot=uint(info.x)*3u;
    uint stream=info.w<0?slot+2u:slot;
    uint stride=info.w<0?(info.w<-255?48u:32u):uint(info.w);
    uint3 ids;
    float3 a,b,c;
    float3x3 world=(float3x3)ti_indexed_triangle(id.x,id.y,a,b,c,ids);
    float3x3 cofactor=float3x3(cross(world[1],world[2]),cross(world[2],world[0]),cross(world[0],world[1]));
    float3 e=mul(world,b-a),f=mul(world,c-a);
    float3 edge[3]={float3(0,0,0),e,f};
    float3 basePoint=uv.x*e+uv.y*f;
    float3 w=float3(1-uv.x-uv.y,uv);
    float3 shift=0,smoothN=0;
    [unroll]for(uint k=0;k<3u;k++){
        float3 raw=asfloat(TI_MESH(stream).Load3(stride*ids[k]+(info.w<0?16u:12u)));
        if(!any(raw))return 0;
        float3 n=hy_unit(mul(cofactor,raw),m.g);
        if(dot(n,m.g)<0)n=-n;
        smoothN+=w[k]*n;
        shift+=w[k]*dot(n,edge[k]-basePoint)*n;
    }
    // A flat tilted normal field has zero displacement up to roundoff.
    // At a short circular arc the weighted tangent planes overestimate
    // the sagitta by a factor of two to second order.
    float roundoff=4.76837158203125e-7f*max(length(e),length(f));
    if(dot(smoothN,l)<=0 || dot(shift,m.g)<=roundoff)return 0;
    m.g=m.n;
    return 0.5f*shift;
}
// Only the occlusion segment moves. The response and the proposal PDF
// are still evaluated from the original receiver to the sampled point.
TiEmitterRay hy_moved_segment(TiEmitterRay r,float3 shift) {
    if(any(shift!=0) && r.distance_to_light<HY_INF) {
        float3 segment=r.direction*r.distance_to_light-shift;
        r.distance_to_light=length(segment);
        r.direction=hy_unit(segment,r.direction);
    }
    return r;
}

// Noise-free direct lighting should not share the history of a stochastic
// irradiance estimate. The matching proposals below exclude these lights.
// Each connection still traces the actual blockers (D84).
float3 hy_exact_lights(HySurface m,float3 pos,float3 v,uint2 id,bool sheets,float2 uv) {
    float3 result=0;
    [loop]for(uint k=0u;k<settings.options.w;++k) {
        TiEmitterRay r=ti_replay(float4(float(k+1u),0.5f,0.5f,1),pos);
        HySurface curved=m;
        float3 shift=hy_terminator(curved,id,uv,r.direction);
        float3 c=hy_evaluate(curved,v,r);
        if(any(c>0))result+=c*hy_sample_visibility(pos+shift,curved.g,id,hy_moved_segment(r,shift),sheets);
    }
    return result;
}

uint hy_residual_light(float u,out float weight){
    uint first=settings.options.w;
    if(settings.region.z==first+1u){
        weight=1;
        return first;
    }
    return ti_static_draw(light_distribution,settings.region.z,u,weight,first);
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

// Uniform directions over a spherical triangle for secondary NEE (D86).
// Arvo's marginal is the area of ABE, with E on arc AC. Invert
// the Van Oosterom-Strackee half-angle formula in tan(angle(A,E)/2).
// Only fresh conditional draws are remapped. Reservoir replay keeps its
// original shared emitter coordinates.
TiEmitterRay hy_secondary_ray(float4 draw,float3 pos) {
#if !TI_DISTANT
    uint key=uint(draw.x)-1u;
    float4 source=TI_LOAD(emitters,ti_emitter_at(key,0));
    [branch]if(source.w==4 || source.w==5) {
        float3 edge=TI_LOAD(emitters,ti_emitter_at(key,2)).xyz;
        float3 side=TI_LOAD(emitters,ti_emitter_at(key,3)).xyz;
        float3 va=TI_LOAD(emitters,ti_emitter_at(key,1)).xyz-pos-(edge+side)/3;
        float3 vb=va+edge,vc=va+side;
        float3 n=cross(edge,side);
        float det=dot(va,n);
        float la=length(va),lb=length(vb),lc=length(vc);
        float norm=la*lb*lc;
        float denom=norm+lc*dot(va,vb)+la*dot(vb,vc)+lb*dot(vc,va);
        float angle=atan2(abs(det),denom);
        // PBRT's stable interval. Decide before looking at either variate.
        [branch]if(angle>=0.00015f && angle<=3.11f && norm>0 && (det<0 || source.w==5)) {
            float3 a=va/la,b=vb/lb,c=vc/lc;
            float3 tangent=normalize(cross(cross(a,c),a));
            float sinPhi,cosPhi;
            sincos(angle*draw.y,sinPhi,cosPhi);
            float x=abs(dot(cross(a,b),tangent))*cosPhi-dot(b,tangent)*sinPhi;
            float y=0.5f*dot(a+b,a+b)*sinPhi;
            float3 end=((x*x-y*y)*a+2*x*y*tangent)/max(x*x+y*y,1e-30f);
            float mu=clamp(1-draw.z*(1-dot(b,end)),-1,1);
            float3 dir=mu*b+sqrt(saturate((1-mu)*(1+mu)))*hy_unit(cross(cross(b,end),b),0);
            float3 co=cross(va,dir);
            float2 uv=max(0,float2(dot(side,co),-dot(edge,co))/dot(dir,n));
            uv/=max(1,uv.x+uv.y);
            float3 delta=va+uv.x*edge+uv.y*side;
            TiEmitterRay r=(TiEmitterRay)0;
            r.distance_to_light=length(delta);
            r.direction=hy_unit(delta,b);
            r.emission=source.xyz;
            r.density=rcp(2*angle);
            r.cone=1;
            ti_mesh_endpoint(key,uv,r);
            return r;
        }
    }
#endif
    return ti_replay(draw,pos);
}

#if HY_OPTICS && HY_SAMPLES && HY_LOCAL_SAMPLES
// Stratify over nearby emitter ranges, then resample the unoccluded BSDF
// estimates (Talbot et al., L6). Compare only the final connection against
// visibility. Keep each range's complementary energy in the global draw.
bool hy_sample_local_groups(HySurface m,float3 pos,float3 v,uint2 id,float3 albedo,bool spec,
                            inout float4 draw,uint seed,out float3 rgb,out float3 irradiance) {
    rgb=0;
    irradiance=0;
    uint active=0;
    float total=0,other=1;
    uint globalKey=uint(max(1.f,draw.x))-1u;
    uint count=hy_local_count();
    [loop]for(uint i=0u;i<count;++i) {
        float w=hy_local_weight(pos,i);
        if(w<=0)continue;
        active|=1u<<i;
        total+=w;
        uint2 range=hy_local_key(i).yz;
        if(draw.x>0 && globalKey>=range.x && globalKey-range.x<range.y)other=1-w;
    }
    if(active==0u)return false;

    float fraction=min(0.75f,total/(1.f+total));
    uint coin=hy_hash(seed^0xcb4cac23u);
    if(hy_next(coin)>=fraction){
        draw.w*=other/(1-fraction);
        return false;
    }

    float sum=0,selected=0;
    TiEmitterRay chosen=(TiEmitterRay)0;
    [loop]while(active!=0u) {
        uint i=firstbitlow(active);
        active&=active-1u;
        uint2 range=hy_local_key(i).yz;
        uint before=hy_light_prefix(range.x);
        uint mass=hy_light_prefix(range.x+range.y)-before;
        if(mass==0u)continue;
        uint key=hy_sample_light_range(range,before,mass,hy_next(coin));
        TiEmitterRay r=hy_secondary_ray(float4(float(key+1u),hy_draw(coin),1),pos);
        float inversePdf=hy_local_weight(pos,i)*float(mass)/TI_LOAD(light_distribution,ti_power_at(key)).z;
        float3 incident;
        float3 glossy=hy_emitter_lobes(m,v,r,spec,incident);
        float3 value=glossy+albedo*incident;
        // The diffuse guide has its own output. Retain positive support for
        // its RGB channels when a textured receiver has a nearly black lobe.
        float target=max(ti_luma(value),ti_luma(albedo)*ti_luma(incident));
        float score=inversePdf*target;
        sum+=score;
        if(hy_next(coin)*sum<score) {
            rgb=value;
            irradiance=incident;
            selected=target;
            chosen=r;
        }
    }
    if(selected>0) {
        float weight=sum/(selected*fraction)*hy_visible(pos,m.g,id,chosen);
        rgb*=weight;
        irradiance*=weight;
    }
    return true;
}
#endif

// Split only the diffuse term of the same light sample and visibility
// test. Emission and the angle-dependent specular response stay local.
float3 hy_sample_light(HySurface m,float3 pos,float3 v,uint2 id,inout uint seed,bool knownDiffuse,
                       out float3 irradiance,bool reflectedConnection=false,bool traceEmitters=false,
                       bool localReceiver=false,bool throughSheets=false,bool residual=false) {
    irradiance=0;
    float3 albedo=knownDiffuse?0:hy_diffuse(m);
    float3 c=0;
    if(any(HY_RADIANCE>0)) {
        float3 d=hy_sun_direction(hy_draw(seed));
        float3 light;
        float3 glossy=hy_lobes(m,v,d,!hy_delta(m) || HY_SUN.w>0,light);
        float3 rgb=HY_RADIANCE*(glossy+albedo*light);
        if(any(rgb>0)){
            TiEmitterRay sun=(TiEmitterRay)0;
            sun.direction=d; sun.distance_to_light=HY_INF; sun.endpoint=~0u;
            float3 visibility=hy_sample_visibility(pos,m.g,id,sun,throughSheets);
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
#if (HY_OPTICS || HY_PROBE) && HY_LOCAL_SAMPLES
        if(localReceiver){
#if HY_OPTICS
            // Keep the original importance draw on half of sharp reflection paths.
            // Both estimators include the global term and a full visibility test.
            if((hy_hash(seed^0x58a6b785u)&1u)==0u){
                float3 local,incident;
                if(hy_sample_local_groups(m,pos,v,id,albedo,!reflectedConnection,draw,seed,local,incident)) {
                    irradiance+=incident;
                    return hy_clean(c+local);
                }
            }else
#endif
                draw=hy_optical_light(pos,draw,seed,throughSheets?TI_RAW(hy_local_table()).z:hy_local_count());
        }
#endif
        float weight=draw.w;
        TiEmitterRay r;
        if(draw.x<0) {
            q=uint2(draw.yz);
            r=hy_sample_sky(TI_LOAD(hy_proposals,q+uint2(0,HY_POOL_SIDE)),
                            TI_LOAD(hy_proposals,q+uint2(0,2u*HY_POOL_SIDE)).xyz);
        } else {
            r=hy_secondary_ray(draw,pos);
        }
#else
        float weight;
        // The static power table alone can starve local fixtures in the
        // presence of large luminous meshes. Mix it with a uniform draw
        // over the analytic prefix. Both draws can choose the same light.
        float2 choice=hy_draw(seed);
        uint key;
        uint count=settings.region.z, fixtures=settings.features.w;
        if(residual && settings.options.w>0u) {
            if(traceEmitters || settings.options.w==count)return hy_clean(c);
            key=hy_residual_light(choice.y,weight);
        }
        else if(traceEmitters) {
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
        TiEmitterRay r=hy_secondary_ray(draw,pos);
#endif
        float3 light;
        float3 glossy=hy_emitter_lobes(m,v,r,!reflectedConnection,light);
        float3 rgb=glossy+albedo*light;
        hy_resample_cap(m,pos,v,albedo,draw.xyz,seed,r,light,rgb,weight);
        if(any(rgb>0)){
            float3 visibility=weight*hy_sample_visibility(pos,m.g,id,r,throughSheets);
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
