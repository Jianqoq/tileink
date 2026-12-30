
// Camera-side chains and diffuse probe rays share the same dielectric
// law. No cached screen color is used to shade a different incident angle.
// [H11,D105] Fresnel, visible-normal sampling and Beer transmittance.
struct LobesH {
    float3 reflection;
    float3 transmission;
    float3 bounce;
    float3 through;
    TiInterface interface_state;
};
// The reflection-only entry always starts with one sample. Only the
// transmission entry can spawn multiple lens or diffuse strata.
#define HY_TRANSMISSION_STRATA (STAGE_trace_optical && !START_REFLECTION && CLOSED_MEDIA && !PRISM)
#define PARTITION_LENS_EMISSION (HY_TRANSMISSION_STRATA && REFRACTION_PSR)
struct PathH {
    float3 org;
    float3 dir;
#if PARTITION_LENS_EMISSION
    float lens_slope;
    float lens_span;
#endif
    float3 weight;
    uint2 surface;
    uint layers;
    uint event;
    uint diffuse_events;
#if STAGE_trace_sample
    bool sky_gloss_sampled;
#endif
#if STAGE_trace_sample && HY_SHEET_GUIDES
    bool straight_probe;
#endif
#if OPTICAL_LIGHT_DENSITY
    uint light_depth,light_steps,light_receivers;
    float light_slope,light_distance;
    bool light_chain;
#endif
    bool crossed_clear;
#if HY_TRANSMISSION_STRATA
    bool split_diffuse;
#endif
#if CAUSTIC_PROBE
    bool beam_chain;
    bool beam_dispersion;
#endif
#if REFRACTION_PSR
    bool guided;
    bool sampled;
#endif
    float2 pdf; // previous BSDF proposal and constant-sky conditional densities
    TiMedia medium;
};
struct ReturnH {
    float3 radiance;
#if PARTITION_LENS_EMISSION
    float3 visible_emission;
    float entrance_reflection;
#endif
    float distance;
    uint source;
    bool exact;
    bool diffuse_receiver;
#if STAGE_trace_sample && PRISM
    bool dispersed;
#endif
#if RECORD_REFRACTION_RECEIVER
    float4 coverage_receiver;
#endif
#if REFRACTION_PSR
    float3 guided;
    float4 guide;
    float guide_distance;
    float confidence;
#if PRISM
    SpectralReceiverH spectral_receiver;
#endif
#endif
};
#if HY_TRANSMISSION_STRATA
struct DiffuseSplitH {
    PathH path;
    Patch hit;
    float3 albedo;
    float probability;
    uint next,dimension,stream;
};
static const uint DIFFUSE_STRATA=4u;
#endif
void add_return_h(inout ReturnH r,PathH a,float3 radiance,bool stochastic=false){
#if REFRACTION_PSR
    if(a.sampled||stochastic)r.guided+=radiance;
    else
#endif
        r.radiance+=radiance;
}
uint event_limit(){
    return LIMITS.z>0?LIMITS.z:2u*LIMITS.y+4u;
}
TiInterface interface_ior_h(Patch hit,TiMedia medium,float ior){
    SurfaceH s=hit.m;
    bool front=(s.flags&SURFACE_FRONT)!=0;
    bool solid=(s.flags&SURFACE_SHEET)==0;
    uint type=((s.flags&SURFACE_OPEN)!=0?16u:0u)|((s.flags&SURFACE_TRANSPORT)!=0?TI_GLASS_BSDF:0u);
    return ti_surface_boundary(medium,hit.primitive.x,front,ior,solid,float(type));
}
TiInterface interface_h(Patch hit,Boundary info,TiMedia medium,uint band){
    return interface_ior_h(hit,medium,ti_band_ior(hit.m.ior,info.dispersion,band));
}
LobesH interface_lobes_h(Patch s,TiInterface face,float3 h){
    LobesH lobes=(LobesH)0;
    lobes.interface_state=face;
    float nv=saturate(dot(s.v,h));
    float ratio=face.from_ior/face.to_ior;
    float fresnel=transmitted_h(nv,ratio);
    float F=glass_f(fresnel,s.m);
    float3 refl=reflect(-s.v,h);
    float alpha=max(.001,s.m.rough*s.m.rough);
    float G=smith_exit_h(dot(s.m.n,refl),alpha*alpha);
    if(s.m.rough==0&&dot(s.m.n,refl)>0)G=1;
    float3 conductor=lerp(s.m.albedo,1,pow(1-nv,5));
    float3 dielectric=lerp(s.m.spec*fresnel,F,s.m.glass);
    lobes.reflection=G*lerp(dielectric,conductor,s.m.metal);
    lobes.bounce=refl;
    if(s.m.glass>0 && face.op!=4u && F<1){
        float3 travel=face.op==0?-s.v:refract(-s.v,h,ratio);
        if(dot(travel,s.ng)<0){
            float masking=(s.m.rough==0||face.op==0)?1:smith_exit_h(-dot(s.m.n,travel),alpha*alpha);
            lobes.through=travel;
            lobes.transmission=(1-F)*(1-s.m.metal)*s.m.glass*masking*s.m.albedo;
        }
    }
    return lobes;
}
LobesH split_interface(Patch s,TiInterface face,float2 uv){
    return interface_lobes_h(s,face,micro_normal(s.m,s.v,uv));
}
// H11. The visible-normal PDF transformed to the reflected direction.
// G1 on the incident direction belongs to the throughput, not the PDF.
float reflection_pdf_h(Patch s,float3 d){
    float nv=dot(s.m.n,s.v);
    if(nv<=0||dot(s.m.n,d)<=0||s.m.rough<=0)return 0;
    float3 h=unit_h(s.v+d,s.m.n);
    float nh=saturate(dot(h,s.m.n));
    float alpha=max(.001,s.m.rough*s.m.rough);
    float a2=alpha*alpha;
    return ggx_ndf_h(nh,a2)*smith_exit_h(nv,a2)/(4*nv);
}

#if DIELECTRIC_RETURN_MIS
// H50. Choose between the masked interface lobes and include that
// probability in the reflected solid-angle density on both MIS sides.
float reflection_probability_h(LobesH lobes){
    float reflected=ti_luma(lobes.reflection);
    float transmitted=ti_luma(lobes.transmission);
    return reflected>0?reflected/(reflected+transmitted):0;
}
LobesH incident_interface_h(Patch s,TiInterface face,Incident light){
    return interface_lobes_h(s,face,unit_h(s.v+light.dir,s.m.n));
}
float3 boundary_gloss_h(Incident light,LobesH lobes){
    return light.flux*light.reflection_pdf*lobes.reflection;
}
#endif

// H11, H25, H35. A secondary light draw chooses one emitter from the
// non-delta suffix. A BSDF continuation can hit any of them. Use the
// joint solid-angle PDFs, including each sampled lobe's probability.
float emitter_mass_h(uint key){
    if(key<LAMPS.y||key>=LAMPS.x)return 0;
    uint start=0;
    if(LAMPS.y>0)start=uint(TI_LOAD(light_distribution,ti_power_at(LAMPS.y-1u)).w);
    uint count=ti_at_total(light_distribution,LAMPS.x)-start;
    return TI_LOAD(light_distribution,ti_power_at(key)).z/float(count);
}
float sky_weight_h(PathH a){
    if(a.pdf.x<=0||LAMPS.w==0||LAMPS.x<=LAMPS.y)return 1;
    // Constant skies draw a cosine hemisphere at the previous vertex.
    // Panoramas use the rotated CDF and its uniform tail, as in ti_sky_sample.
    float conditional=TI_RAW(42u).w!=0?a.pdf.y:ti_sky_density(a.dir);
    return ti_power(a.pdf.x,emitter_mass_h(LAMPS.x-1u)*conditional);
}
uint mesh_key_h(TiHit hit){
    // Shared mesh_hit_index layout. The bit mask identifies a TLAS slot,
    // then the primitive gives the triangle in that instance's light range.
    uint block=hit.obj>>6u;
    if(block>=TI_RAW(41u).w)return ~0u;
    uint4 page=TI_POINT_ROW(TI_POINT_COUNT+block);
    uint2 half_page=(hit.obj&32u)!=0u?page.yw:page.xz;
    uint bit=1u<<(hit.obj&31u);
    if((half_page.x&bit)==0)return ~0u;
    uint rank=countbits(half_page.x&(bit-1u));
    uint2 range=TI_POINT_ROW(TI_POINT_COUNT+half_page.y+rank).xy;
    return hit.prim<range.y?range.x+hit.prim:~0u;
}
float mesh_weight_h(PathH a,TiHit hit){
    if(a.pdf.x<=0)return 1;
    uint key=mesh_key_h(hit);
    if(key==~0u)return 1;
    uint kind=uint(TI_LOAD(emitters,ti_emitter_at(key,0u)).w);
    MeshConeH cone=mesh_cone_h(key,kind,a.org);
    float density;
    if(cone.half_angle>0)density=rcp(2*cone.half_angle);
    else{
        float projected=-.5*dot(a.dir,cross(cone.edge_u,cone.edge_v));
        if(kind==5u)projected=abs(projected);
        if(projected<=0)return 1;
        density=hit.t*hit.t/projected;
    }
    return isfinite(density)?ti_power(a.pdf.x,emitter_mass_h(key)*density):1;
}
#if CAUSTIC_PROBE || STAGE_plan_caustic || STAGE_trace_caustic
// H43. Both transport directions use the same measurable path domain.
bool beam_interface_h(Patch h,Boundary b,TiInterface face){
    return h.m.glass>0 && h.m.rough==0 && b.volume.rate==0 &&
           (face.op==1u || face.op==2u);
}
// H45. The emitter walk and the reversed probe own the same delta paths.
// A blocked or zero-weight transmission is not by itself total reflection.
bool beam_step_h(Patch hit,Boundary boundary,LobesH lobes,bool transmit,uint depth){
    TiInterface face=lobes.interface_state;
    if(!beam_interface_h(hit,boundary,face))return false;
    if(transmit)return true;
    if(depth==0u||face.from_ior<=face.to_ior||dot(lobes.bounce,hit.ng)<=0)return false;
    float cosine=saturate(dot(hit.v,hit.m.n));
    float ratio=face.from_ior/face.to_ior;
    return (1-cosine*cosine)*ratio*ratio>=1;
}
bool beam_bends_h(float3 incident,float3 outgoing){
    // A plane-parallel slab preserves the far-field direction. Retain its
    // broad transmitted light in the probes and ignore roundoff in reversals.
    float3 d=outgoing-incident;
    return dot(d,d)>1.e-8;
}
#endif
#if CAUSTIC_PROBE
bool beam_owns_emitter_h(PathH a,PathH start,TiHit hit){
    bool covered=a.beam_dispersion||(settings.layout_info.y&4u)!=0u;
    if(!a.beam_chain||!covered||a.medium.depth!=0u||!beam_bends_h(start.dir,a.dir))return false;
    uint key=mesh_key_h(hit);
    if(key<LAMPS.z||key>=settings.features.z)return false;
    if(uint(TI_LOAD(emitters,ti_emitter_at(key,0u)).w)==5u)return true;
    float3 u=TI_LOAD(emitters,ti_emitter_at(key,2u)).xyz;
    float3 v=TI_LOAD(emitters,ti_emitter_at(key,3u)).xyz;
    return dot(cross(u,v),a.dir)<0;
}
#endif
#if REFRACTION_PSR
// H39. An old shadow may disappear even when the current ray is unoccluded.
// Include both ends of the caster's motion when testing visibility history.
bool crosses_moving_caster_h(ShadowSegment ray){
    uint2 range=TI_RAW(55u).zw;
    float3 inv=lerp(-1,1,step(0,ray.dir))/max(abs(ray.dir),1.e-20);
    [loop]for(uint i=0u;i<range.y;++i){
        uint row=range.x+2*i;
        float3 a=(asfloat(TI_RAW(row)).xyz-ray.origin)*inv;
        float3 b=(asfloat(TI_RAW(row+1u)).xyz-ray.origin)*inv;
        float3 lo=min(a,b),hi=max(a,b);
        if(max(0,max(lo.x,max(lo.y,lo.z)))<=min(ray.distance,min(hi.x,min(hi.y,hi.z))))return true;
    }
    return false;
}
#endif
float3 incident_visibility_h(Patch s,Incident light,TiMedia media,bool in_fog
#if REFRACTION_PSR
    ,bool track,inout float confidence
#endif
){
#if WITH_VOLUME
    if(in_fog&&light.distance>0)
        return volume_visibility_h(media,s.x,light.dir,light.distance,s.primitive,light.end,s.ng);
#endif
#if REFRACTION_PSR
    if(track&&confidence>0&&light.distance>0){
        ShadowSegment ray;
        float3 visible=visibility_rgb(s,light,ray);
        if(crosses_moving_caster_h(ray))confidence=0;
        return visible;
    }
#endif
    return visibility_rgb(s,light);
}
float diffuse_pdf_h(Patch s,float3 d){
    float cosine=dot(s.m.n,d);
    if(cosine*dot(s.ng,d)<=0)return 0;
    return (cosine>=0?1-s.m.back:s.m.back)*abs(cosine)/PI_H;
}
// A probe or optical ray has no screen-space reservoir at its new receiver.
// Draw independently there. The sampling measure is the same as at the lens.
#if STAGE_trace_sample
float probe_sky_roughness(SurfaceH m){
    bool split=LAMPS.w!=0u&&TI_RAW(42u).w==0u&&m.glass==0&&
        (m.metal>0||any(m.spec>0));
    return split?m.rough:0;
}

float3 probe_sky_gloss(Patch s,float2 u){
    // Single-sample MIS [H68, Veach §9]. Sample either the HDR map or
    // the actual visible GGX normals, with one visibility query per draw.
    float3 dir,radiance;
    float sky_pdf;
    bool sky_draw=u.x<.5;
    u.x=frac(2*u.x);
    if(sky_draw){
        ti_sky_sample(u,dir,radiance,sky_pdf);
#if TI_POINT_PROGRAM
        radiance=ti_program_sky(dir,radiance);
#endif
    }else{
        dir=reflect(-s.v,micro_normal(s.m,s.v,u));
        radiance=sky_color(dir);
        sky_pdf=ti_sky_density(dir);
    }
    Incident light=evaluate_connection(s,dir,radiance,INF_H,~0u,true);
    float pdf=.5*(sky_pdf+light.reflection_pdf);
    if(pdf<=0||!any(light.glossy>0))return 0;
    // The dedicated edge ends at the sky without another material event.
    // A covered sheet or an opaque hit belongs to the regular continuation.
    float visible=ti_transmittance(s.x,dir,0,INF_H,s.primitive,~0u,255u,s.ng,false,false);
    return light.glossy*(visible/pdf);
}
#endif
float3 shade_hit(Patch s,float3 rho,uint2 pixel,uint stage,uint sample_id,float glossy_proposal,float diffuse_proposal,bool keep_both,
#if STAGE_trace_sample
                 float sky_roughness,
#endif
                 TiInterface face,TiMedia media,bool in_fog
#if DIELECTRIC_RETURN_MIS
                  ,bool sample_boundary,float emitter_draw_weight
#endif
#if OPTICAL_LIGHT_DENSITY
                  ,bool cached_reflection
#endif
#if REFRACTION_PSR
                 ,bool track,inout float confidence,bool split_delta,out float3 exact,inout float receiver_distance
#endif
){
#if REFRACTION_PSR
    exact=0;
#endif
    if((s.m.flags&SURFACE_FLAT)!=0)return 0;
    float3 L=0;
#if STAGE_trace_sample
    // The first unoccluded sky return has its own estimator. Other
    // emitters and longer paths keep the regularized probe estimator.
    if(sky_roughness>0){
        Patch sky_hit=s;
        sky_hit.m.rough=sky_roughness;
        L+=probe_sky_gloss(sky_hit,sample_square(pixel,stage+103u,sample_id));
    }
#endif
    // A zero unshadowed contribution needs no visibility query [H62].
    // Keep any query used for motion confidence or a mirror receiver guide.
    // The daylight disk still belongs to the complete environment
    // distribution here. Its primary shadow signal owns no secondary light.
    if(KEY_COLOR.w!=0&&!DAYLIGHT_KEY){
        Incident k=key_connection(s,sample_square(pixel,stage+3u,sample_id));
#if DIELECTRIC_RETURN_MIS
        if(sample_boundary)k.glossy=boundary_gloss_h(k,incident_interface_h(s,face,k));
#endif
        float3 radiance=rho*k.irradiance+k.glossy;
        bool visibility_guide=false;
#if REFRACTION_PSR
        visibility_guide=track&&confidence>0&&k.distance>0;
#endif
        [branch]if(any(radiance!=0)||visibility_guide){
            L+=radiance*incident_visibility_h(s,k,media,in_fog
#if REFRACTION_PSR
                                             ,track,confidence
#endif
                                             );
        }
    }
    [loop]for(uint i=0;i<LAMPS.y;++i){
        Incident delta=connection(s,make_sample(i,.5),true);
#if DIELECTRIC_RETURN_MIS
        if(sample_boundary)delta.glossy=boundary_gloss_h(delta,incident_interface_h(s,face,delta));
#endif
        float3 radiance=rho*delta.irradiance+delta.glossy;
        bool visibility_guide=false;
#if REFRACTION_PSR
        visibility_guide=track&&confidence>0&&delta.distance>0;
#endif
        [branch]if(any(radiance!=0)||visibility_guide){
            radiance*=incident_visibility_h(s,delta,media,in_fog
#if REFRACTION_PSR
                                             ,track,confidence
#endif
                                             );
        }
#if REFRACTION_PSR
        if(split_delta)exact+=radiance;
        else
#endif
            L+=radiance;
    }
    if(LAMPS.x>LAMPS.y
#if DIELECTRIC_RETURN_MIS
       &&emitter_draw_weight>0
#endif
    ){
        float inv;
        SampleH pick=choose_light(pixel,stage,sample_id,inv);
        float pdf;
        Incident c=connection(s,pick,true,pdf);
#if STAGE_trace_sample
        if(sky_roughness>0&&pick.light+1u==LAMPS.x)c.glossy=0;
#endif
#if REFRACTION_PSR
        bool mapped_emitters=(LIMITS.w&8u)!=0u;
        if(mapped_emitters&&split_delta&&glossy_proposal==0&&diffuse_proposal==0&&DIRECT_CFG.x>1u){
            // H51. Resample the unshadowed mirror receiver signal before
            // tracing visibility. The light's texture participates in the
            // target; each candidate keeps its own solid-angle proposal.
            float target=sample_target(c,rho);
            float sum=target*inv;
            uint seed=dimension_seed(pixel,stage+677u)+sample_id*DIRECT_CFG.x;
            [loop]for(uint i=1u;i<DIRECT_CFG.x;++i){
                float trial_inv;
                SampleH trial=choose_light(pixel,stage+1024u*i,sample_id,trial_inv);
                Incident value=connection(s,trial,true);
                float trial_target=sample_target(value,rho);
                float weight=trial_target*trial_inv;
                if(weight<=0||!isfinite(weight))continue;
                sum+=weight;
                if(uniform_h(seed+i)*sum<weight){
                    c=value;
                    target=trial_target;
                }
            }
            inv=target>0?sum/(target*float(DIRECT_CFG.x)):0;
        }
#endif
        // Delta lights have no competing BSDF hit. Each continuous lobe
        // is weighted against the probability of actually drawing it.
        if(diffuse_proposal>0&&pdf>0)
            c.irradiance*=ti_power(pdf/inv,diffuse_proposal*diffuse_pdf_h(s,c.dir));
#if DIELECTRIC_RETURN_MIS
        if(sample_boundary){
            LobesH lobes=incident_interface_h(s,face,c);
            c.glossy=boundary_gloss_h(c,lobes);
            if(glossy_proposal>0&&pdf>0&&any(c.glossy>0)){
                float probability=keep_both?1:reflection_probability_h(lobes);
                c.glossy*=ti_power(pdf/inv,probability*glossy_proposal*c.reflection_pdf);
            }
        }else
#endif
        if(glossy_proposal>0&&pdf>0&&any(c.glossy>0)){
            bool reflects=true;
            if(s.m.glass>0&&!keep_both){
                // Replay the branch for this direction. A transmission-only
                // half vector has no reflected proposal, even at a glass hit.
                LobesH l=interface_lobes_h(s,face,unit_h(s.v+c.dir,s.m.n));
                reflects=!any(l.transmission>0);
            }
            if(reflects)c.glossy*=ti_power(pdf/inv,glossy_proposal*c.reflection_pdf);
        }
#if DIELECTRIC_RETURN_MIS
        inv*=emitter_draw_weight;
#endif
#if OPTICAL_LIGHT_DENSITY
        if(cached_reflection&&pick.light>=LAMPS.z&&pick.light<OPTICAL_MESH_END)
            c.glossy=0;
#endif
        float3 radiance=rho*c.irradiance+c.glossy;
        bool receiver_guide=false;
#if REFRACTION_PSR && defined(TI_OPAQUE_SCENE) && !HY_SHEET_GUIDES && !TI_NEE_EXCLUSIONS
        receiver_guide=split_delta&&c.distance>0&&any(c.irradiance>0);
#endif
        bool visibility_guide=false;
#if REFRACTION_PSR
        visibility_guide=track&&confidence>0&&c.distance>0;
#endif
        [branch]if(!any(radiance!=0)&&!receiver_guide&&!visibility_guide)return sane(L);
        float3 visible;
#if REFRACTION_PSR && defined(TI_OPAQUE_SCENE) && !HY_SHEET_GUIDES && !TI_NEE_EXCLUSIONS
        if(receiver_guide){
            ShadowSegment shadow;
            visible=visibility_rgb(s,c,shadow);
            if(track&&confidence>0&&crosses_moving_caster_h(shadow))confidence=0;
            // H51. A planar mirror gives NRD the virtual diffuse receiver.
            // Its direct-light guide starts there. For a blocked sample,
            // use the nearest blocker, and use the source distance if lit.
            float distance=any(visible>0)?shadow.distance:blocker_distance(s,shadow,shadow.distance);
            receiver_distance=clamp(distance,1.e-7,65504.);
        }else
#endif
        visible=incident_visibility_h(s,c,media,in_fog
#if REFRACTION_PSR
                                      ,track,confidence
#endif
                                      );
        L+=radiance*(inv*visible);
    }
    return sane(L);
}

bool continue_path(inout PathH a,Patch at,LobesH lobes,bool transmit,bool secondary=false){
    if(a.event>=event_limit())return false;
    float3 v=transmit?lobes.through:lobes.bounce;
    float3 weight=transmit?lobes.transmission:lobes.reflection;
    if(!any(weight>0))return false;
#if STAGE_trace_sample && HY_SHEET_GUIDES
    // H65. Thin-sheet transmission has through == -view [D59]. The
    // direct shadow segment already evaluates it as colored visibility.
    a.straight_probe=a.straight_probe&&transmit&&lobes.interface_state.op==0u&&
        (at.m.flags&SURFACE_SHEET)!=0u;
#endif
    if(transmit){
        bool enter=lobes.interface_state.op!=2u;
        if(enter&&a.layers>=LIMITS.y)return false;
        a.layers+=uint(enter);
        if(!ti_cross(a.medium,lobes.interface_state,at.primitive.x))return false;
#if STAGE_trace_optical && CLOSED_MEDIA
        if(lobes.interface_state.op==1u&&ti_volume(a.medium).rate==0)a.crossed_clear=true;
#endif
    }
    // The lens does not explicitly sample intersectable glossy emitters.
    // Transmission and delta reflection have no competing light direction.
    a.pdf=0;
#if STAGE_trace_sample
    a.sky_gloss_sampled=false;
#endif
    if(secondary&&!transmit&&at.m.rough>0&&
       (dot(at.ng,v)>0||(at.m.flags&SURFACE_CURVED)!=0)){
        a.pdf.x=reflection_pdf_h(at,v);
        a.pdf.y=(1-at.m.back)*saturate(dot(at.m.n,v))/PI_H;
    }
    a.org=at.x;
    a.dir=v;
    a.weight*=weight;
#if REFRACTION_PSR
    a.sampled=a.sampled||at.m.rough>0;
#endif
#if PARTITION_LENS_EMISSION
    if(!transmit)a.lens_slope=0;
#endif
    a.surface=at.primitive;
    ++a.event;
    return true;
}
// H35, D89. Matte receivers seen through a closed dielectric can receive
// light across the same boundary. Their cosine walks keep the medium stack.
bool continue_diffuse_h(inout PathH a,Patch s,float3 rho,float2 u,float probability){
    bool rear=u.x<s.m.back;
    float side=rear?s.m.back:1-s.m.back;
    u.x=saturate((u.x-(rear?0:s.m.back))/side);
    a.dir=cosine_h(u,rear?-s.m.n:s.m.n);
    if(dot(a.dir,rear?-s.ng:s.ng)<=0)return false;
    a.org=s.x;
    a.surface=s.primitive;
#if STAGE_trace_sample && HY_SHEET_GUIDES
    a.straight_probe=false;
#endif
    float pdf=diffuse_pdf_h(s,a.dir);
    a.pdf=float2(probability*pdf,pdf);
    a.weight*=rho*(rear?s.m.back_color:1)/probability;
    ++a.event;
    ++a.diffuse_events;
#if REFRACTION_PSR
    a.sampled=true;
#endif
    return true;
}
bool scene_cast(PathH a,out TiHit h,bool locate=true){
    uint entry=a.medium.depth>0?a.medium.ids[ti_media_top(a.medium.depth)]:~0u;
    if(!ti_trace_from(a.org,a.dir,0,INF_H,255u,a.surface,entry,h))return false;
    if(locate)ti_resolve_geometry(h,a.dir,true);
    return true;
}
// A delta chain does not acquire a wider footprint just because its
// first intersection belongs to another object.
bool has_continuation(SurfaceH m){
    if(m.glass>0)return true;
    return optical_lobe(m) && (m.metal>0||any(m.spec>0));
}
#if STAGE_trace_sample
// H27. Integrate a finite directional footprint at the first diffuse
// probe hit. The base bin covers 4*pi/N. Its projected slope disk has
// radius squared 1/(N-1), with variance R^2/4 along each axis.
// Add the two-axis normal variance to GGX alpha squared. The original
// surface remains unchanged for camera rays, ideal events and glass.
float probe_roughness_h(float alpha,float variance){
    // Limit the regularization to alpha 0.3, and never narrow a lobe.
    return sqrt(max(alpha,sqrt(min(.09,alpha*alpha+variance))));
}
float filter_probe_hit(inout Patch hit,Boundary boundary,float distance,float footprint,bool sample_sky){
    if(hit.m.rough<=0||hit.m.glass>0||
       (hit.m.metal<=0&&!any(hit.m.spec>0)))return 0;
    float slope_sq=rcp(max(1.,float(level_info(0u).y)-1.));
    float angular_sine_sq=4*slope_sq/((1+slope_sq)*(1+slope_sq));
    float projected_scale=distance/max(footprint,1.e-12);
    float normal_variance=.25*projected_scale*projected_scale*angular_sine_sq*boundary.normal_change_sq;
    float alpha=hit.m.rough*hit.m.rough;
    // Sample the sky's directional lobe explicitly. It still spans the
    // variation in surface normals across the projected footprint [H68].
    float sky_roughness=sample_sky?probe_sky_roughness(hit.m):0;
    if(sky_roughness>0)sky_roughness=probe_roughness_h(alpha,normal_variance);
    hit.m.rough=probe_roughness_h(alpha,.5*slope_sq+normal_variance);
    return sky_roughness;
}
#endif

#if DIELECTRIC_RETURN_MIS
// H50. At the depth cap a BSDF draw replaces, with equal probability,
// the continuous light draw. Only endpoints also supported by that light
// draw belong to this estimate. Do not continue shading another vertex.
float3 terminal_boundary_light_h(PathH ray,Patch hit,TiInterface face,float2 xi,float footprint
#if OPTICAL_LIGHT_DENSITY
                                 ,bool cached_mesh
#endif
){
    LobesH lobes=split_interface(hit,face,xi);
    ray.org=hit.x;
    ray.dir=lobes.bounce;
    ray.surface=hit.primitive;
    ray.pdf=float2(reflection_pdf_h(hit,ray.dir),(1-hit.m.back)*saturate(dot(hit.m.n,ray.dir))/PI_H);
    if(ray.pdf.x<=0||(dot(hit.ng,ray.dir)<=0&&(hit.m.flags&SURFACE_CURVED)==0))return 0;
    TiHit endpoint;
    if(!scene_cast(ray,endpoint)){
        if(LAMPS.w==0||emitter_mass_h(LAMPS.x-1u)<=0)return 0;
        return 2*lobes.reflection*sky_color(ray.dir)*sky_weight_h(ray);
    }
    uint light_key=mesh_key_h(endpoint);
#if OPTICAL_LIGHT_DENSITY
    if(cached_mesh&&light_key<OPTICAL_MESH_END)return 0;
#endif
    if(emitter_mass_h(light_key)<=0)return 0;
    Patch light=decode_hit(endpoint,-ray.dir,footprint);
    TiVolume volume=ti_volume(ray.medium);
    return 2*lobes.reflection*ti_beer(volume,endpoint.t,true)*light.m.emit*mesh_weight_h(ray,endpoint);
}
#endif

ReturnH follow_h(PathH start,uint2 p,uint stream,uint band,float footprint,bool allow_screen,bool probe,
    bool allow_suffix_roulette
#if REFRACTION_PSR
    ,PsrPathH psr
#endif
){
    ReturnH result=(ReturnH)0;
    result.exact=true;
#if REFRACTION_PSR
    result.confidence=1;
#endif
    PathH a=start;
#if STAGE_trace_sample && HY_SHEET_GUIDES
    a.straight_probe=probe;
#endif
    PathH extra=(PathH)0;
    bool next_extra=false;
#if HY_TRANSMISSION_STRATA
    DiffuseSplitH split=(DiffuseSplitH)0;
#endif
    uint remaining=event_limit()+1u;
    [loop]while(remaining>0){
        --remaining;
#if (STAGE_trace_sample || STAGE_trace_optical) && !CONTINUE_GLASS && !PRISM
        // H71, H72, Veach and PBRT. Sample the suffix once. Keep the
        // first indirect probe vertex and the first two reflection vertices.
        // Scale the surviving suffix without changing its MIS proposals.
        uint thinning_event=probe?1u:3u;
        bool thin=allow_suffix_roulette&&(LIMITS.w&1u)!=0u&&VIEW_ID==0u&&
            a.event==thinning_event&&a.layers==0u&&a.medium.depth==0u&&
            !a.crossed_clear&&!next_extra;
#if REFRACTION_PSR
        thin=thin&&!psr.mirror&&!a.guided;
#endif
        if(thin){
            float initial=max(start.weight.x,max(start.weight.y,start.weight.z));
            float current=max(a.weight.x,max(a.weight.y,a.weight.z));
            // Bound the compensation factor to four for a single draw.
            float chance=clamp(current/max(initial,1.e-20),.25,1.);
            uint dimension=dimension_seed(p,stream+887u+8u*a.event);
            if(uniform_h(dimension+FRAME_NO)>=chance)break;
            a.weight/=chance;
        }
#endif
        TiHit h;
        bool screen_found=false;
#if STAGE_trace_optical && !SKIP_SCREEN && !CONTINUE_GLASS
        if(allow_screen&&a.event==1u)screen_found=screen_cast(from_screen(p),a.dir,h);
#endif
        bool found=screen_found;
        if(!screen_found)found=scene_cast(a,h,false);
#if REFRACTION_PSR
        if(a.guided&&result.guide_distance==0)
            result.guide_distance=found?max(1.e-7,h.t):65504.;
#endif
        if(result.source==0){
            result.source=screen_found?2u:found?1u:3u;
            result.distance=found?h.t:INF_H;
        }
        bool first=probe&&a.event==0;
        if(!found){
            bool direct_sky=first;
#if STAGE_trace_sample
            direct_sky=direct_sky||a.sky_gloss_sampled;
#endif
#if STAGE_trace_sample && HY_SHEET_GUIDES
            direct_sky=direct_sky||(a.straight_probe&&LAMPS.w!=0u);
#endif
            if(!direct_sky)add_return_h(result,a,a.weight*sky_color(a.dir)*sky_weight_h(a));
        }else{
#if OPTICAL_LIGHT_DENSITY
            if(a.light_receivers!=0u&&a.diffuse_events==0u)a.light_distance+=h.t;
#endif
#if PARTITION_LENS_EMISSION
            a.lens_span+=a.lens_slope*h.t;
#endif
            Boundary info;
            float3 dn[2];
            // World hits can reuse the posed vertices loaded for material
            // interpolation. A screen hit already has its resolved geometry.
            Patch hit=decode_footprint_h(h,-a.dir,footprint,(TiFootprint)0,info,dn,!screen_found);
#if REFRACTION_PSR && !PRISM
            if(psr.active&&psr.rough_transmission)
                psr.radius+=h.t*psr.spread;
#endif
#if REFRACTION_PSR
            if(psr.active&&psr.mirror&&!planar_mirror_h(hit.m)){
                if(hit.m.glass==0&&hit.m.back==0&&!has_continuation(hit.m)){
                    bool stationary_receiver;
                    result.guide=mirror_psr_guide_h(psr,p,h,hit,stationary_receiver);
                    a.guided=result.guide.z>0&&result.guide.z<min(asfloat(TI_RAW(37u).x),65504.);
                    if(!a.guided)result.guide=0;
                    result.diffuse_receiver=any(diffuse_h(hit.m,hit.v)>0);
                    if(a.guided&&stationary_receiver&&TI_RAW(55u).w!=0u){
                        // H49. A stationary background can disocclude inside
                        // the mirror as a foreground object's swept bound moves.
                        ShadowSegment view_segment={a.org,a.dir,h.t};
                        if(crosses_moving_caster_h(view_segment))result.confidence=0;
                    }
                }
                psr.active=false;
            }
#endif
#if RECORD_REFRACTION_RECEIVER
            if(psr.active && result.coverage_receiver.w==0 && !has_continuation(hit.m)){
                result.coverage_receiver=float4(hit.x,coverage_receiver_key_h(h.obj,a.medium.depth>0));
            }
#endif
            TiInterface face=interface_h(hit,info,a.medium,band);
#if STAGE_trace_sample && PRISM
            result.dispersed=result.dispersed||(hit.m.glass>0&&info.dispersion!=0);
#endif
            TiVolume volume=(TiVolume)0;
            bool in_fog=false;
            // A missing entry at a closed exit means the ray started
            // inside. Every other empty-stack segment is in vacuum.
            bool inferred_medium=face.op==3u&&(hit.m.flags&SURFACE_OPEN)==0&&hit.m.glass>0;
            [branch]if(a.medium.depth>0u||inferred_medium){
                if(inferred_medium)volume=info.volume;
                else volume=ti_volume(a.medium);
#if WITH_VOLUME
                in_fog=a.medium.depth>0u&&volume.rate>0;
                if(in_fog){
                    // Direct-only mode keeps one order. The remaining optical
                    // event budget bounds additional collisions in this segment.
                    uint orders=TI_RAW(31u).z>0u?max(1u,event_limit()-a.event):1u;
                    uint seed=mix_h(dimension_seed(p,stream+8u*a.event+401u)+FRAME_NO);
                    add_return_h(result,a,a.weight*volume_scatter_h(a.medium,volume,a.org,a.dir,h.t,seed,orders),true);
                    result.exact=false;
                }
#endif
                a.weight*=ti_beer(volume,h.t,true);
            }
            if(!first&&any(hit.m.emit>0)
#if OPTICAL_LIGHT_DENSITY
               &&!(a.light_chain&&a.light_steps>0u&&
                   mesh_key_h(h)<OPTICAL_MESH_END)
#endif
#if CAUSTIC_PROBE
               &&!beam_owns_emitter_h(a,start,h)
#endif
            ){
#if STAGE_trace_sample && HY_SHEET_GUIDES
                // H65. Keep an emitter outside the direct proposal, and
                // every path that reflected or refracted at a real interface.
                bool direct_mesh=a.straight_probe&&emitter_mass_h(mesh_key_h(h))>0;
                if(!direct_mesh){
#endif
                float3 emission=a.weight*hit.m.emit*mesh_weight_h(a,h);
#if PARTITION_LENS_EMISSION
                // Resolve camera-visible emitters at the refracted footprint.
                // Illumination and reflected emitters remain stochastic.
                if(a.lens_slope>0&&a.diffuse_events==0u&&hit.m.glass==0&&
                   a.lens_span>pixel_width(hit.m.depth))
                    result.visible_emission+=emission;
                else
#endif
                    add_return_h(result,a,emission);
#if STAGE_trace_sample && HY_SHEET_GUIDES
                }
#endif
            }
            if((hit.m.flags&SURFACE_FLAT)==0 && any(a.weight>0)){
                bool bounce=has_continuation(hit.m)&&a.event<event_limit();
#if STAGE_trace_sample
                float sky_roughness=0;
                if(first)sky_roughness=filter_probe_hit(hit,info,h.t,footprint,!in_fog&&a.medium.depth==0);
#endif
                bool keep_both=a.medium.depth>0&&face.op==2u&&!next_extra&&a.event+1u<event_limit();
                float3 rho=diffuse_h(hit.m,hit.v);
                uint dim=stream+8u*a.event;
                float matte_proposal=0;
#if STAGE_trace_optical && CLOSED_MEDIA
                // H53. Diffuse and dielectric events share the same path
                // budget. A separate diffuse cap cuts off the reflected
                // lighting that fills a shadow inside a closed medium.
                if(a.crossed_clear&&volume.rate==0&&TI_RAW(31u).z>0u&&hit.m.glass==0&&
                   a.event<event_limit()&&any(rho>0)){
                    float matte=ti_luma(rho);
                    float glossy=bounce?ti_luma(mirror_tint(hit.m,saturate(dot(hit.v,hit.m.n)))):0;
                    matte_proposal=matte/(matte+glossy);
                    result.diffuse_receiver=true;
                    result.exact=false;
#if REFRACTION_PSR
                    // Only the first matte vertex on the principal camera
                    // chain owns the guide. Both camera branches accumulate
                    // their stochastic lighting in the reconstructed signal.
                    if(psr.active&&!bounce&&hit.m.back==0&&hit.m.metal==0&&!any(hit.m.spec>0)
#if !PRISM
                       &&(!psr.rough_transmission||
                          (a.diffuse_events==0u&&psr.radius<=pixel_width(hit.m.depth)))
#endif
                    ){
                        result.guide=psr_guide_h(psr,p,h,hit);
#if PRISM
                        result.spectral_receiver.position=hit.x;
                        result.spectral_receiver.normal=hit.ng;
                        result.spectral_receiver.object=h.obj;
#endif
                        // H39. Equal virtual depth and normal can straddle a
                        // real change in incoming-light visibility at a pane.
                        if(a.medium.depth>0u)result.guide.w=-result.guide.w-1;
                        a.guided=result.guide.z>0&&result.guide.z<min(asfloat(TI_RAW(37u).x),65504.);
                        if(!a.guided)result.guide=0;
                        psr.active=false;
                    }
#endif
                }
#endif
#if REFRACTION_PSR && !PRISM
                if(psr.rough_transmission&&hit.m.glass==0)psr.active=false;
#endif
                float glossy_proposal=bounce&&hit.m.rough>0?1-matte_proposal:0;
#if DIELECTRIC_RETURN_MIS
                // H54. The first probe hit on a rough dielectric also
                // needs a reflected proposal. Otherwise rare mesh-light
                // connections in the narrow GGX peak get their full weight
                // and seed a bright reconstructed patch.
#if HY_TRANSMISSION_STRATA
                // H59. A broad camera ray can see a finite emitter by
                // reflecting at a glass exit before its first matte vertex.
                // Use the actual interior BSDF and the same lobe probability
                // in the two competing MIS densities (Walter et al., Veach).
                bool camera_exit=a.split_diffuse&&a.diffuse_events==0u&&face.op==2u;
#else
                bool camera_exit=false;
#endif
                bool sample_boundary=((a.crossed_clear&&a.diffuse_events>0u)||first||camera_exit)&&
                    hit.m.rough>0&&hit.m.glass>0&&(hit.m.flags&(SURFACE_SHEET|SURFACE_OPEN))==0;
                bool terminal_boundary=sample_boundary&&!bounce&&face.op==2u&&
                    LAMPS.x>LAMPS.y&&!in_fog;
                sample_boundary=sample_boundary&&(bounce||terminal_boundary);
                bool terminal_reflection=terminal_boundary&&sample_square(p,dim+7u,FRAME_NO).x<.5;
                float emitter_draw_weight=terminal_boundary?(terminal_reflection?0:2):1;
                if(terminal_boundary)glossy_proposal=1;
#endif
                float diffuse_draws=1;
#if HY_TRANSMISSION_STRATA
                if(a.split_diffuse&&!next_extra&&matte_proposal>0&&a.diffuse_events==0u)
                    diffuse_draws=DIFFUSE_STRATA;
#endif
#if OPTICAL_LIGHT_DENSITY
                bool cache_lobe=a.light_depth>a.light_steps&&
                    hit.m.glass>0&&(hit.m.flags&(SURFACE_SHEET|SURFACE_OPEN))==0;
                bool cached_terminal=cache_lobe&&terminal_boundary;
                bool cached_reflection=cached_terminal||(bounce&&cache_lobe&&(a.light_chain||hit.m.rough>0));
                if(hit.m.glass==0){
                    // A new matte vertex starts a new emitter suffix. The
                    // prior estimate only owned its consecutive glass steps.
                    a.light_depth=0;
                    a.light_steps=0;
                    a.light_chain=false;
                    // Project the entrance lobe over the actual distance to
                    // the receiver. The camera-to-glass segment is upstream.
                    if(a.light_receivers==1u&&a.diffuse_events==0u&&matte_proposal>0&&
                       start.light_slope*a.light_distance<=pixel_width(hit.m.depth))
                        a.light_receivers=event_limit();
                    if(a.diffuse_events<a.light_receivers&&matte_proposal>0&&hit.m.back==0&&a.layers<=LIMITS.y){
                        uint remaining_depth=event_limit()-a.event;
                        a.light_depth=min(OPTICAL_LIGHT_DEPTH,remaining_depth);
                        float3 light=optical_light_density(hit.x,hit.ng,h.obj,LIMITS.y-a.layers,remaining_depth);
                        add_return_h(result,a,a.weight*rho*light,true);
                    }
                }
#endif
                if(any(rho>0)||hit.m.rough>0){
#if REFRACTION_PSR
                    float3 exact;
#endif
                    bool reflect_proposal=keep_both;
#if DIELECTRIC_RETURN_MIS
                    reflect_proposal=reflect_proposal||terminal_boundary;
                    if(terminal_reflection){
                        float2 xi=sample_square(p,dim+4u,FRAME_NO);
                        float3 terminal=terminal_boundary_light_h(a,hit,face,xi,footprint
#if OPTICAL_LIGHT_DENSITY
                                                                 ,cached_terminal
#endif
                        );
                        add_return_h(result,a,a.weight*terminal,true);
                    }
#endif
                    add_return_h(result,a,a.weight*shade_hit(hit,rho,p,dim,FRAME_NO,glossy_proposal,
                                                             diffuse_draws*matte_proposal,reflect_proposal,
#if STAGE_trace_sample
                                                             sky_roughness,
#endif
                                                             face,a.medium,in_fog
#if DIELECTRIC_RETURN_MIS
                                                             ,sample_boundary,emitter_draw_weight
#endif
#if OPTICAL_LIGHT_DENSITY
                                                             ,cached_reflection
#endif
#if REFRACTION_PSR
                                                             ,a.guided&&a.diffuse_events==0u&&TI_RAW(55u).w!=0u,result.confidence,
                                                             a.guided&&psr.mirror,exact,result.guide_distance
#endif
                                                             ),true);
#if REFRACTION_PSR
                    result.radiance+=a.weight*exact;
#endif
                    if(any(rho>0)&&LAMPS.x>LAMPS.y)result.exact=false;
                }
                bool matte_ray=matte_proposal>0&&sample_square(p,dim+6u,FRAME_NO).x<matte_proposal;
                if(matte_ray){
                    float2 u=sample_square(p,dim+4u,FRAME_NO);
#if HY_TRANSMISSION_STRATA
                    if(diffuse_draws>1){
                        // H49. Four equal-measure cells in the cosine
                        // sampler at this receiver. Keep the common eye
                        // path and replay the unused samples after this ray.
                        a.weight/=float(DIFFUSE_STRATA);
                        a.split_diffuse=false;
                        split.path=a;
                        split.hit=hit;
                        split.albedo=rho;
                        split.probability=matte_proposal;
                        split.next=1u;
                        split.dimension=dim+4u;
                        split.stream=stream;
                        u*=.5;
                    }
#endif
                    if(continue_diffuse_h(a,hit,rho,u,matte_proposal)){
                        a.pdf.x*=diffuse_draws;
                        continue;
                    }
                }else if(bounce){
                    float2 xi=sample_square(p,dim+4u,FRAME_NO);
                    LobesH lobes=split_interface(hit,face,xi);
                    bool transmission=any(lobes.transmission>0);
#if PARTITION_LENS_EMISSION && DIELECTRIC_RETURN_MIS
                    // H59. The entrance refraction and the first interior
                    // reflection have different projected angular footprints.
                    if(a.event==1u&&a.lens_slope>0&&face.op==2u)
                        result.entrance_reflection=reflection_probability_h(lobes);
#endif
#if DIELECTRIC_RETURN_MIS
                    float branch_probability=1;
                    if(sample_boundary&&!keep_both){
                        float reflected=reflection_probability_h(lobes);
                        transmission=sample_square(p,dim+7u,FRAME_NO).x>=reflected;
                        branch_probability=transmission?1-reflected:reflected;
                    }
#endif
                    if(hit.m.rough>0)result.exact=false;
                    // Preserve the first nonzero internal return. A matching
                    // exit is free in the layer budget but consumes depth.
#if OPTICAL_LIGHT_DENSITY
                    if(cache_lobe){
                        ++a.light_steps;
                        a.light_chain=cached_reflection;
                    }else{
                        a.light_depth=0;
                        a.light_chain=false;
                    }
#endif
                    if(keep_both&&transmission&&any(lobes.reflection>0)){
                        extra=a;
#if CAUSTIC_PROBE
                        // Partial Fresnel returns remain in the probe estimate.
                        extra.beam_chain=false;
#endif
                        next_extra=continue_path(extra,hit,lobes,false,true);
                    }
#if CAUSTIC_PROBE
                    if(a.beam_chain)
                        a.beam_chain=beam_step_h(hit,info,lobes,transmission,a.medium.depth);
#endif
#if REFRACTION_PSR
                    // The first clear-glass reconstruction covers a
                    // camera outside the solid and a single medium at
                    // a time. Nested or inferred boundaries retain the
                    // regular optical reconstruction.
                    if(psr.active&&transmission&&(face.op==3u||(face.op==1u&&a.medium.depth>0u)))
                        psr.active=false;
#endif
                    if(continue_path(a,hit,lobes,transmission,true)){
#if STAGE_trace_sample
                        a.sky_gloss_sampled=sky_roughness>0&&!transmission;
#endif
#if CAUSTIC_PROBE
                        a.beam_dispersion=a.beam_dispersion||info.dispersion!=0;
#endif
#if REFRACTION_PSR
                        if(psr.active){
                            psr.active=psr.mirror?
                                !transmission&&planar_mirror_h(hit.m)&&dot(hit.m.n,hit.ng)>0.99999:
                                psr_interface_h(hit,info)&&(hit.m.glass>0||!transmission);
#if !PRISM
                            if(psr.rough_transmission)
                                psr.active=transmission&&hit.m.glass>0&&psr_planar_interface_h(hit,info);
#endif
                            if(psr.active)psr_push_h(psr,hit,h,transmission?face.from_ior/face.to_ior:0);
                        }
#endif
                        a.pdf.x*=1-matte_proposal;
                        a.weight/=1-matte_proposal;
#if DIELECTRIC_RETURN_MIS
                        a.pdf.x*=branch_probability;
                        a.weight/=branch_probability;
#endif
                        continue;
                    }
                }
            }
        }
        if(next_extra){
            a=extra;
            next_extra=false;
#if HY_TRANSMISSION_STRATA
        }else if(split.next>0u&&split.next<DIFFUSE_STRATA){
            bool continued=false;
            [loop]while(split.next<DIFFUSE_STRATA&&!continued){
                uint i=split.next++;
                float2 xi=sample_square(p,split.dimension+64u*i,FRAME_NO);
                xi=.5*(xi+float2(i&1u,i>>1u));
                a=split.path;
                continued=continue_diffuse_h(a,split.hit,split.albedo,xi,split.probability);
                if(continued){
                    a.pdf.x*=float(DIFFUSE_STRATA);
                    stream=split.stream+512u*i;
                }
            }
            if(!continued)break;
#endif
        }else break;
#if REFRACTION_PSR
        psr.active=false;
#endif
        remaining=event_limit()-a.event+1u;
    }
    result.radiance=sane(result.radiance);
#if REFRACTION_PSR
    result.guided=sane(result.guided);
#endif
    return result;
}
PathH new_path(){
    PathH state=(PathH)0;
    state.weight=1;
    state.medium=ti_media(1);
    return state;
}
