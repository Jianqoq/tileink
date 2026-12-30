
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
struct PathH {
    float3 org;
    float3 dir;
    float3 weight;
    uint2 surface;
    uint layers;
    uint event;
    float2 pdf; // previous reflection and constant-sky conditional densities
    TiMedia medium;
};
struct ReturnH {
    float3 radiance;
    float distance;
    uint source;
    bool exact;
};
uint event_limit(){
    return LIMITS.z>0?LIMITS.z:2u*LIMITS.y+4u;
}
TiInterface interface_h(Patch hit,Boundary info,TiMedia medium,uint band){
    SurfaceH s=hit.m;
    bool front=(s.flags&SURFACE_FRONT)!=0;
    bool solid=(s.flags&SURFACE_SHEET)==0;
    uint type=((s.flags&SURFACE_OPEN)!=0?16u:0u)|((s.flags&SURFACE_TRANSPORT)!=0?TI_GLASS_BSDF:0u);
    float ior=ti_band_ior(s.ior,info.dispersion,band);
    return ti_surface_boundary(medium,hit.primitive.x,front,ior,solid,float(type));
}
LobesH interface_lobes_h(Patch s,TiInterface face,float3 h){
    LobesH lobes=(LobesH)0;
    lobes.interface_state=face;
    float nv=saturate(dot(s.v,h));
    float ratio=face.from_ior/face.to_ior;
    float F=glass_f(transmitted_h(nv,ratio),s.m);
    float3 refl=reflect(-s.v,h);
    float alpha=max(.001,s.m.rough*s.m.rough);
    float G=smith_exit_h(dot(s.m.n,refl),alpha*alpha);
    if(s.m.rough==0&&dot(s.m.n,refl)>0)G=1;
    float3 conductor=lerp(s.m.albedo,1,pow(1-nv,5));
    float3 dielectric=lerp(s.m.spec*transmitted_h(nv,ratio),F,s.m.glass);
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

// H11, H25. A secondary light draw chooses one emitter from the entire
// non-delta suffix. The continuation can hit any of them, independently
// of the emitter chosen for this pixel. Use the joint solid-angle PDFs.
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
float mesh_weight_h(PathH a,TiHit hit){
    if(a.pdf.x<=0)return 1;
    // Shared mesh_hit_index layout. The bit mask identifies a TLAS slot,
    // then the primitive gives the triangle in that instance's light range.
    uint block=hit.obj>>6u;
    if(block>=TI_RAW(41u).w)return 1;
    uint4 page=TI_POINT_ROW(TI_POINT_COUNT+block);
    uint2 half_page=(hit.obj&32u)!=0u?page.yw:page.xz;
    uint bit=1u<<(hit.obj&31u);
    if((half_page.x&bit)==0)return 1;
    uint rank=countbits(half_page.x&(bit-1u));
    uint2 range=TI_POINT_ROW(TI_POINT_COUNT+half_page.y+rank).xy;
    if(hit.prim>=range.y)return 1;
    uint key=range.x+hit.prim;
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
float3 incident_visibility_h(Patch s,Incident light,TiMedia media,bool in_fog){
#if WITH_VOLUME
    if(in_fog&&light.distance>0)
        return volume_visibility_h(media,s.x,light.dir,light.distance,s.primitive,light.end,s.ng);
#endif
    return visibility_rgb(s,light);
}
// A probe or optical ray has no screen-space reservoir at its new receiver.
// Draw independently there. The sampling measure is the same as at the lens.
float3 shade_hit(Patch s,uint2 pixel,uint stage,uint sample_id,bool compete,bool keep_both,
                 TiInterface face,TiMedia media,bool in_fog){
    if((s.m.flags&SURFACE_FLAT)!=0)return 0;
    float3 L=0;
    // The daylight disk still belongs to the complete environment
    // distribution here. Its primary shadow signal owns no secondary light.
    if(KEY_COLOR.w!=0&&!DAYLIGHT_KEY){
        Incident k=key_connection(s,sample_square(pixel,stage+3u,sample_id));
        L+=sum_incident(s,k)*incident_visibility_h(s,k,media,in_fog);
    }
    [loop]for(uint i=0;i<LAMPS.y;++i){
        Incident delta=connection(s,make_sample(i,.5),true);
        L+=sum_incident(s,delta)*incident_visibility_h(s,delta,media,in_fog);
    }
    if(LAMPS.x>LAMPS.y){
        float inv;
        SampleH pick=choose_light(pixel,stage,sample_id,inv);
        float pdf;
        Incident c=connection(s,pick,true,pdf);
        // Only reflected radiance competes. Diffuse, analytical lights and
        // terminal vertices have no alternative estimator in this loop.
        if(compete&&pdf>0&&any(c.glossy>0)){
            bool reflects=true;
            if(s.m.glass>0&&!keep_both){
                // Replay the branch for this direction. A transmission-only
                // half vector has no reflected proposal, even at a glass hit.
                LobesH l=interface_lobes_h(s,face,unit_h(s.v+c.dir,s.m.n));
                reflects=!any(l.transmission>0);
            }
            if(reflects)c.glossy*=ti_power(pdf/inv,reflection_pdf_h(s,c.dir));
        }
        L+=sum_incident(s,c)*(inv*incident_visibility_h(s,c,media,in_fog));
    }
    return sane(L);
}

bool continue_path(inout PathH a,Patch at,LobesH lobes,bool transmit,bool secondary=false){
    if(a.event>=event_limit())return false;
    float3 v=transmit?lobes.through:lobes.bounce;
    float3 weight=transmit?lobes.transmission:lobes.reflection;
    if(!any(weight>0))return false;
    if(transmit){
        bool enter=lobes.interface_state.op!=2u;
        if(enter&&a.layers>=LIMITS.y)return false;
        a.layers+=uint(enter);
        if(!ti_cross(a.medium,lobes.interface_state,at.primitive.x))return false;
    }
    // The lens does not explicitly sample intersectable glossy emitters.
    // Transmission and delta reflection have no competing light direction.
    a.pdf=0;
    if(secondary&&!transmit&&at.m.rough>0&&
       (dot(at.ng,v)>0||(at.m.flags&SURFACE_CURVED)!=0)){
        a.pdf.x=reflection_pdf_h(at,v);
        a.pdf.y=(1-at.m.back)*saturate(dot(at.m.n,v))/PI_H;
    }
    a.org=at.x;
    a.dir=v;
    a.weight*=weight;
    a.surface=at.primitive;
    ++a.event;
    return true;
}
bool scene_cast(PathH a,out TiHit h){
    uint entry=a.medium.depth>0?a.medium.ids[ti_media_top(a.medium.depth)]:~0u;
    if(!ti_trace_from(a.org,a.dir,0,INF_H,255u,a.surface,entry,h))return false;
    ti_resolve_geometry(h,a.dir,true);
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
void filter_probe_hit(inout Patch hit,Boundary boundary,float distance,float footprint){
    if(hit.m.rough<=0||hit.m.glass>0||
       (hit.m.metal<=0&&!any(hit.m.spec>0)))return;
    float slope_sq=rcp(max(1.,float(level_info(0u).y)-1.));
    float angular_sine_sq=4*slope_sq/((1+slope_sq)*(1+slope_sq));
    float projected_scale=distance/max(footprint,1.e-12);
    float variance=.5*slope_sq
        +.25*projected_scale*projected_scale*angular_sine_sq*boundary.normal_change_sq;
    float alpha=hit.m.rough*hit.m.rough;
    // Limit the regularization to alpha 0.3, and never narrow a lobe.
    hit.m.rough=sqrt(max(alpha,sqrt(min(.09,alpha*alpha+variance))));
}
#endif

ReturnH follow_h(PathH start,uint2 p,uint stream,uint band,float footprint,bool allow_screen,bool probe){
    ReturnH result=(ReturnH)0;
    result.exact=true;
    PathH a=start;
    PathH extra=(PathH)0;
    bool next_extra=false;
    uint remaining=event_limit()+1u;
    [loop]while(remaining>0){
        --remaining;
        TiHit h;
        bool screen_found=false;
#if STAGE_trace_optical && !SKIP_SCREEN && !CONTINUE_GLASS
        if(allow_screen&&a.event==1u)screen_found=screen_cast(from_screen(p),a.dir,h);
#endif
        bool found=screen_found;
        if(!screen_found)found=scene_cast(a,h);
        if(result.source==0){
            result.source=screen_found?2u:found?1u:3u;
            result.distance=found?h.t:INF_H;
        }
        bool first=probe&&a.event==0;
        if(!found){
            if(!first)result.radiance+=a.weight*sky_color(a.dir)*sky_weight_h(a);
        }else{
            Boundary info;
            Patch hit=decode_hit(h,-a.dir,footprint,false,info);
            TiInterface face=interface_h(hit,info,a.medium,band);
            TiVolume volume=ti_volume(a.medium);
            // A missing entry means that this segment started inside.
            if(face.op==3u&&(hit.m.flags&SURFACE_OPEN)==0 && hit.m.glass>0)volume=info.volume;
            bool in_fog=false;
#if WITH_VOLUME
            in_fog=a.medium.depth>0u&&volume.rate>0;
            if(in_fog){
                // Direct-only mode keeps one order. The remaining optical
                // event budget bounds additional collisions in this segment.
                uint orders=TI_RAW(31u).z>0u?max(1u,event_limit()-a.event):1u;
                uint seed=mix_h(dimension_seed(p,stream+8u*a.event+401u)+FRAME_NO);
                result.radiance+=a.weight*volume_scatter_h(a.medium,volume,a.org,a.dir,h.t,seed,orders);
                result.exact=false;
            }
#endif
            a.weight*=ti_beer(volume,h.t,true);
            if(!first&&any(hit.m.emit>0))
                result.radiance+=a.weight*hit.m.emit*mesh_weight_h(a,h);
            if((hit.m.flags&SURFACE_FLAT)==0 && any(a.weight>0)){
                bool bounce=has_continuation(hit.m)&&a.event<event_limit();
#if STAGE_trace_sample
                if(first)filter_probe_hit(hit,info,h.t,footprint);
#endif
                bool keep_both=a.medium.depth>0&&face.op==2u&&!next_extra&&a.event+1u<event_limit();
                float3 rho=diffuse_h(hit.m,hit.v);
                if(any(rho>0)||hit.m.rough>0){
                    uint dim=stream+8u*a.event;
                    result.radiance+=a.weight*shade_hit(hit,p,dim,FRAME_NO,bounce&&hit.m.rough>0,
                                                       keep_both,face,a.medium,in_fog);
                    if(any(rho>0)&&LAMPS.x>LAMPS.y)result.exact=false;
                }
                if(bounce){
                    float2 xi=sample_square(p,stream+8u*a.event+4u,FRAME_NO);
                    LobesH lobes=split_interface(hit,face,xi);
                    bool transmission=any(lobes.transmission>0);
                    if(hit.m.rough>0)result.exact=false;
                    // Preserve the first nonzero internal return. A matching
                    // exit is free in the layer budget but consumes depth.
                    if(keep_both&&transmission&&any(lobes.reflection>0)){
                        extra=a;
                        next_extra=continue_path(extra,hit,lobes,false,true);
                    }
                    if(continue_path(a,hit,lobes,transmission,true))continue;
                }
            }
        }
        if(!next_extra)break;
        a=extra;
        next_extra=false;
        remaining=event_limit()-a.event+1u;
    }
    result.radiance=sane(result.radiance);
    return result;
}
PathH new_path(){
    PathH state=(PathH)0;
    state.weight=1;
    state.medium=ti_media(1);
    return state;
}
