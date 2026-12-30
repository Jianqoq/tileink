// Screen hits and scene hits use one outgoing direction and one material
// evaluation [H2,H8]. Reconstruct only on the rough branch. A sparse quad
// changes lanes each frame without assigning skipped rays a stale label.
bool trace_lane(uint2 p,SurfaceH m){
    if(FILTERS.y==0 || m.glass>0 || m.rough<=0)return true;
    float density=max(OPTICS.z,1-m.rough/max(OPTICS.y,1.e-6));
    uint lane=(p.x&1u)|((p.y&1u)<<1u);
    uint rank=(lane+dimension_seed(p>>1u,173u)+FRAME_NO)&3u;
    return float(rank)+uniform_h(dimension_seed(p>>1u,174u)+FRAME_NO)<4*density;
}
float3 source_color(uint k){
    return float3(k==1u,k==2u,k==3u);
}
float4 optical_h(uint2 p,Patch s,Boundary info,LobesH lobes,uint band,bool transmission
#if REFRACTION_PSR
    ,out float4 guided,out float4 guide
#endif
){
#if REFRACTION_PSR
    guided=0;guide=0;
    PsrPathH psr=(PsrPathH)0;
    psr.active=transmission&&psr_interface_h(s,info)&&lobes.interface_state.op==1u;
    psr.previous=TI_RAW(55u).x!=0u;
    if(psr.active)psr_push_h(psr,s,primary_hit(p),lobes.interface_state.from_ior/lobes.interface_state.to_ior);
#endif
    PathH ray=new_path();
    if(!continue_path(ray,s,lobes,transmission))return 0;
    if(lobes.interface_state.op==3u&&(s.m.flags&SURFACE_OPEN)==0u&&s.m.glass>0)
        ray.weight*=ti_beer(info.volume,receiver(p,0u).w,true);
    ReturnH record=follow_h(ray,p,transmission?241u:89u,band,pixel_width(s.m.depth),!transmission,false
#if REFRACTION_PSR
        ,psr
#endif
    );
#if REFRACTION_PSR
    guided=float4(record.guided,record.guide_distance>0?record.guide_distance:65504.);
    guide=record.guide;
#endif
    if(VIEW_ID==15u)return float4(source_color(record.source),1);
    float distance=clamp(record.distance,1.e-7,65504.);
    // Positive distances above the regular hit range identify noise
    // from a diffuse receiver reached through a closed interface.
    if(transmission&&record.diffuse_receiver)distance+=DIFFUSE_TRANSMISSION_OFFSET;
    return float4(record.radiance,record.exact && s.m.rough==0?-distance:distance);
}
void trace_optical(uint2 p){
    float4 mirror=0,glass=0;
#if REFRACTION_PSR
    float4 guided=0,guide=0;
#if !CONTINUE_GLASS
    float4 unused_signal,unused_guide;
#endif
#endif
    Patch s=from_screen(p);
    if(s.m.depth>0 && (s.m.flags&SURFACE_FLAT)==0 && (optical_lobe(s.m)||s.m.glass>0)){
        Boundary info=(Boundary)0;
#if CLOSED_MEDIA || PRISM
        if(s.m.glass>0)
            s=decode_hit(primary_hit(p),s.v,pixel_width(s.m.depth),true,info);
#endif
        float2 u=sample_square(p,73u,FRAME_NO);
#if PRISM
        [loop]for(uint band=0u;band<3u;band++){
#else
        {
            const uint band=1u;
#endif
            TiInterface face=interface_h(s,info,ti_media(1),band);
            LobesH lobes=split_interface(s,face,u);
#if !CONTINUE_GLASS
            if(optical_lobe(s.m)&&trace_lane(p,s.m)){
                float4 value=optical_h(p,s,info,lobes,band,false
#if REFRACTION_PSR
                    ,unused_signal,unused_guide
#endif
                );
#if PRISM
                mirror[band]=value[band];
                if(band==1u)mirror.w=value.w;
#else
                mirror=value;
#endif
            }
#endif
#if !START_REFLECTION
            if(s.m.glass>0 && LIMITS.y!=0 && VIEW_ID!=15u){
                float4 value=optical_h(p,s,info,lobes,band,true
#if REFRACTION_PSR
                    ,guided,guide
#endif
                );
#if PRISM
                glass[band]=value[band];
                if(band==1u)glass.w=value.w;
#else
                glass=value;
#endif
            }
#endif
        }
    }
#if REFRACTION_PSR
    psr_out[p]=guided;
    psr_out[p+uint2(0,SIZE.y)]=guide;
#endif
#if CONTINUE_GLASS
    dst[p]=glass;
#else
    dst[p]=mirror;
#if !START_REFLECTION
    guide_out[p]=glass;
#endif
#endif
}
