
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
LobesH split_interface(Patch s,TiInterface face,float2 uv){
    LobesH lobes=(LobesH)0;
    lobes.interface_state=face;
    float3 h=micro_normal(s.m,s.v,uv);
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
bool continue_path(inout PathH a,Patch at,LobesH lobes,bool transmit){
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
            if(!first)result.radiance+=a.weight*sky_color(a.dir);
        }else{
            Boundary info;
            Patch hit=decode_hit(h,-a.dir,footprint,false,info);
            TiInterface face=interface_h(hit,info,a.medium,band);
            TiVolume volume=ti_volume(a.medium);
            // A missing entry means that this segment started inside.
            if(face.op==3u&&(hit.m.flags&SURFACE_OPEN)==0 && hit.m.glass>0)volume=info.volume;
            a.weight*=ti_beer(volume,h.t,true);
            float3 emission=first?0:hit.m.emit;
            result.radiance+=a.weight*emission;
            if((hit.m.flags&SURFACE_FLAT)==0 && any(a.weight>0)){
                bool bounce=has_continuation(hit.m)&&a.event<event_limit();
                float3 rho=diffuse_h(hit.m,hit.v);
                if(any(rho>0)||hit.m.rough>0){
                    uint dim=stream+8u*a.event;
                    result.radiance+=a.weight*shade_hit(hit,p,dim,FRAME_NO,false);
                    if(any(rho>0)&&LAMPS.x>LAMPS.y)result.exact=false;
                }
                if(bounce){
                    float2 xi=sample_square(p,stream+8u*a.event+4u,FRAME_NO);
                    LobesH lobes=split_interface(hit,face,xi);
                    bool transmission=any(lobes.transmission>0);
                    if(hit.m.rough>0)result.exact=false;
                    // Preserve the first nonzero internal return. A matching
                    // exit is free in the layer budget but consumes depth.
                    if(a.medium.depth>0&&face.op==2u&&transmission&&!next_extra&&
                        a.event+1u<event_limit()&&any(lobes.reflection>0)){
                        extra=a;
                        next_extra=continue_path(extra,hit,lobes,false);
                    }
                    if(continue_path(a,hit,lobes,transmission))continue;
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
