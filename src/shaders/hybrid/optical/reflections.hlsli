// Screen hits and scene hits use one outgoing direction and one material
// evaluation [H2,H8]. Reconstruct only on the rough branch. A sparse quad
// changes lanes each frame without assigning skipped rays a stale label.
bool trace_lane(uint2 p,SurfaceH m){
#if START_REFLECTION && REFRACTION_PSR && !PRISM
    if(VIEW_ID!=0u || m.glass>0 || m.rough<=0)return true;
#else
    if(FILTERS.y==0 || m.glass>0 || m.rough<=0)return true;
#endif
    float density=max(OPTICS.z,1-m.rough/max(OPTICS.y,1.e-6));
    uint lane=(p.x&1u)|((p.y&1u)<<1u);
    uint rank=(lane+dimension_seed(p>>1u,173u)+FRAME_NO)&3u;
    return float(rank)+uniform_h(dimension_seed(p>>1u,174u)+FRAME_NO)<4*density;
}
float3 source_color(uint k){
    return float3(k==1u,k==2u,k==3u);
}
#if CLOSED_MEDIA && !PRISM
float transmission_slope_h(SurfaceH s,TiInterface face){
    return s.rough*s.rough*abs(1-face.from_ior/face.to_ior);
}
#endif
float4 optical_h(uint2 p,Patch s,Boundary info,LobesH lobes,uint band,bool transmission,uint stream,bool split_diffuse
#if REFRACTION_PSR
    ,out float4 guided,out float4 guide
#if PARTITION_LENS_EMISSION
    ,out float3 visible_emission,out float entrance_reflection
#endif
#if PRISM
    ,out SpectralReceiverH spectral_receiver
#endif
#endif
#if RECORD_REFRACTION_RECEIVER
    ,out float4 coverage_receiver
#endif
){
#if RECORD_REFRACTION_RECEIVER
    coverage_receiver=0;
#endif
#if REFRACTION_PSR
    guided=0;guide=0;
#if PARTITION_LENS_EMISSION
    visible_emission=0;
    entrance_reflection=0;
#endif
#if PRISM
    spectral_receiver=(SpectralReceiverH)0;
#endif
    PsrPathH psr=(PsrPathH)0;
    psr.mirror=(LIMITS.w&4u)!=0&&!transmission&&planar_mirror_h(s.m)&&dot(s.m.n,s.ng)>0.99999;
    psr.active=psr.mirror||(transmission&&psr_interface_h(s,info)&&lobes.interface_state.op==1u);
#if !PRISM
    psr.rough_transmission=transmission&&s.m.rough>0&&optical_lobe(s.m)&&
        psr_planar_interface_h(s,info)&&lobes.interface_state.op==1u;
    psr.active=psr.active||psr.rough_transmission;
#endif
    psr.previous=TI_RAW(55u).x!=0u;
    if(psr.active)psr_push_h(psr,s,primary_hit(p),
        psr.mirror?0:lobes.interface_state.from_ior/lobes.interface_state.to_ior);
#endif
    PathH ray=new_path();
#if PARTITION_LENS_EMISSION
    if(transmission&&split_diffuse)
        ray.lens_slope=transmission_slope_h(s.m,lobes.interface_state);
#endif
#if OPTICAL_LIGHT_DENSITY
    // H56. The first matte hit decides whether the entrance footprint
    // permits another lookup at later matte receivers.
    ray.light_receivers=uint(transmission);
    ray.light_slope=transmission_slope_h(s.m,lobes.interface_state);
#endif
#if HY_TRANSMISSION_STRATA
    ray.split_diffuse=split_diffuse;
#endif
    if(!continue_path(ray,s,lobes,transmission))return 0;
    if(lobes.interface_state.op==3u&&(s.m.flags&SURFACE_OPEN)==0u&&s.m.glass>0)
        ray.weight*=ti_beer(info.volume,receiver(p,0u).w,true);
    bool allow_screen=!transmission;
#if REFRACTION_PSR
    // A physical scene hit also supplies the real primitive and prior pose.
    if(psr.mirror)allow_screen=false;
#endif
    bool thin_suffix=!transmission&&s.m.glass==0&&s.m.rough>0;
    ReturnH record=follow_h(ray,p,stream,band,pixel_width(s.m.depth),allow_screen,false,thin_suffix
#if REFRACTION_PSR
        ,psr
#endif
    );
#if RECORD_REFRACTION_RECEIVER
    coverage_receiver=record.coverage_receiver;
#endif
#if REFRACTION_PSR
    guide=record.guide;
#if PARTITION_LENS_EMISSION
    visible_emission=record.visible_emission;
    entrance_reflection=record.entrance_reflection;
#endif
#if PRISM
    spectral_receiver=record.spectral_receiver;
#endif
    if(guide.z>0){
        guided=float4(record.guided,record.guide_distance>0?record.guide_distance:65504.);
        if(psr.mirror){
            if(!record.diffuse_receiver)guided.w=0;
            if(record.confidence==0)guide.xy=2;
        }
        return float4(record.radiance,record.confidence);
    }
    // H41. A smooth transmission can return a sharp emitter and a
    // stochastic internal path even without an eligible PSR receiver.
    // Keep their sum partitioned and mark the fallback guide in alpha.
    if(transmission&&s.m.rough==0&&record.diffuse_receiver){
        guided=float4(record.guided,-1);
    }else{
        record.radiance+=record.guided;
    }
#endif
    if(VIEW_ID==15u)return float4(source_color(record.source),1);
    float distance=clamp(record.distance,1.e-7,65504.);
    // Positive distances above the regular hit range identify noise
    // from a diffuse receiver reached through a closed interface.
    if(transmission&&record.diffuse_receiver)distance+=DIFFUSE_TRANSMISSION_OFFSET;
    return float4(record.radiance,record.exact && s.m.rough==0?-distance:distance);
}
#if START_REFLECTION && REFRACTION_PSR && !PRISM
// H70. Keep consecutive launches on the same sampling rank across
// 2 x 2 tiles. All lanes still initialize their own output pixel.
uint2 rough_launch_h(uint2 p){
    if(VIEW_ID!=0u||any((SIZE&1u)!=0u))return p;
    uint2 tile_extent=SIZE>>1u;
    uint tiles=tile_extent.x*tile_extent.y;
    uint index=p.x+SIZE.x*p.y;
    uint phase=index/tiles;
    uint tile=index%tiles;
    uint2 quad=uint2(tile%tile_extent.x,tile/tile_extent.x);
    uint lane=(phase-dimension_seed(quad,173u)-FRAME_NO)&3u;
    return (quad<<1u)+uint2(lane&1u,lane>>1u);
}
#endif
void trace_optical(uint2 p){
#if START_REFLECTION && REFRACTION_PSR && !PRISM
    p=rough_launch_h(p);
#endif
    float4 mirror=0,glass=0;
#if RECORD_REFRACTION_RECEIVER
    float4 coverage_receiver=0;
#endif
#if REFRACTION_PSR
    float4 guided=0,guide=0;
#if !CONTINUE_GLASS
    float4 unused_signal,unused_guide;
#if PARTITION_LENS_EMISSION
    float3 unused_emission;
    float unused_reflection;
#endif
#if PRISM
    SpectralReceiverH unused_receiver;
#endif
#endif
#if PRISM && !START_REFLECTION
    float4 band_signal[3], band_guide[3];
    SpectralReceiverH band_receiver[3];
    float confidence=1;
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
            bool reflective=optical_lobe(s.m);
            if(reflective&&trace_lane(p,s.m)){
                float4 value=optical_h(p,s,info,lobes,band,false,89u,false
#if REFRACTION_PSR
                    ,unused_signal,unused_guide
#if PARTITION_LENS_EMISSION
                    ,unused_emission,unused_reflection
#endif
#if PRISM
                    ,unused_receiver
#endif
#endif
#if RECORD_REFRACTION_RECEIVER
                    ,coverage_receiver
#endif
                );
#if PRISM
                mirror[band]=value[band];
                if(band==1u)mirror.w=value.w;
#else
                mirror=value;
#endif
#if REFRACTION_PSR
                if(unused_guide.z>0&&band==1u){
                    guided=unused_signal;
                    guide=unused_guide;
                }
#endif
            }
#if START_REFLECTION && REFRACTION_PSR && !PRISM
            else if(reflective)mirror.w=ROUGH_REFLECTION_NOT_TRACED;
#endif
#endif
#if !START_REFLECTION
            if(s.m.glass>0 && LIMITS.y!=0 && VIEW_ID!=15u){
                uint strata=1u;
                float angular_width=0;
#if CLOSED_MEDIA && !PRISM
                // A projected GGX lobe narrower than a camera pixel needs
                // no additional quadrature. Use its normal-incidence Snell
                // slope so grazing rays do not change the sampling rate.
                angular_width=transmission_slope_h(s.m,face);
                if(STRATIFY_TRANSMISSION && info.volume.rate==0 && face.op==1u &&
                   (s.m.flags&(SURFACE_SHEET|SURFACE_OPEN))==0u &&
                   angular_width*s.m.depth>pixel_width(s.m.depth))strata=4u;
#endif
                float4 value=0;
#if PARTITION_LENS_EMISSION
                float3 emission=0;
                uint emitting_samples=0;
                float reflection_coverage=0;
#endif
                float2 near_hits=INF_H, far_hits=0;
                uint matte=0u;
#if REFRACTION_PSR && !PRISM
                float4 receiver_guide=0;
                float receiver_hit_distance=0;
                float confidence=1,alignment=-2.;
                float3 refracted_center=refract(-s.v,s.m.n,face.from_ior/face.to_ior);
#endif
                [loop]for(uint k=0u;k<strata;++k){
                    uint stream=241u+1024u*k;
                    LobesH sample_lobes=lobes;
                    if(strata>1u){
                        float2 jitter=sample_square(p,73u+1024u*k,FRAME_NO);
                        float2 cell=(jitter+float2(k&1u,k>>1u))*.5;
                        sample_lobes=split_interface(s,face,cell);
                    }
#if PARTITION_LENS_EMISSION
                    float3 visible_emission;
                    float entrance_reflection;
#endif
                    float4 ray=optical_h(p,s,info,sample_lobes,band,true,stream,strata>1u
#if REFRACTION_PSR
#if PRISM
                        ,band_signal[band],band_guide[band],band_receiver[band]
#else
                        ,guided,guide
#if PARTITION_LENS_EMISSION
                        ,visible_emission,entrance_reflection
#endif
#endif
#endif
#if RECORD_REFRACTION_RECEIVER
                        ,coverage_receiver
#endif
                    );
                    if(strata==1u){
                        value=ray;
                        break;
                    }
#if REFRACTION_PSR && !PRISM
                    if(guide.z>0){
                        ray.rgb+=guided.rgb;
                        confidence=min(confidence,ray.w);
                        // Use the sample closest to the geometric refraction
                        // as the guide. All four energy samples are retained.
                        float agreement=dot(sample_lobes.through,refracted_center);
                        if(agreement>alignment){
                            alignment=agreement;
                            receiver_guide=guide;
                            receiver_hit_distance=guided.w;
                        }
                        ray.w=0;
                    }
#endif
#if PARTITION_LENS_EMISSION
                    emission+=visible_emission*.25;
                    emitting_samples+=uint(any(visible_emission>0));
                    reflection_coverage+=entrance_reflection*.25;
#endif
                    value.rgb+=ray.rgb*.25;
                    float d=ray.w;
                    if(d>=DIFFUSE_TRANSMISSION_OFFSET){
                        ++matte;
                        d-=DIFFUSE_TRANSMISSION_OFFSET;
                    }
                    if(d>0){
                        near_hits.y=min(near_hits.y,max(near_hits.x,d));
                        far_hits.y=max(far_hits.y,min(far_hits.x,d));
                        near_hits.x=min(near_hits.x,d);
                        far_hits.x=max(far_hits.x,d);
                    }
                }
                if(strata>1u){
                    float nearest=near_hits.x==INF_H?0:near_hits.x;
                    // H37. The two middle samples detect mixed depths
                    // without letting one far outlier drop diffuse support.
                    float gap=max(0,far_hits.y-near_hits.y);
                    float median=gap>0?.5*(near_hits.y+far_hits.y):nearest;
                    float footprint=max(angular_width*median,pixel_width(s.m.depth+median));
                    float support=(matte*.25)*footprint/max(footprint,gap);
                    // Positive FP16 hit distance and an 8-bit support weight
                    // are stored as one exact 24-bit integer in float32.
                    uint packed=f32tof16(nearest)|(uint(round(255*support))<<15u);
                    value.w=float(STRATIFIED_TRANSMISSION_BIT|packed);
#if REFRACTION_PSR && !PRISM
                    if(receiver_guide.z>0){
                        guide=receiver_guide;
#if PARTITION_LENS_EMISSION
                        // Keep the prior signal when a subpixel receiver owns
                        // the virtual guide, including mixed-width samples.
                        value.rgb+=emission;
#endif
                        guided=float4(value.rgb,receiver_hit_distance);
                        value=float4(0,0,0,confidence);
#if PARTITION_LENS_EMISSION
                    }else{
                        // H58. A second stratum confirms the visible-emitter
                        // signal. Isolated high-energy returns stay in REBLUR.
                        float support=float(emitting_samples>=2u);
                        guided=float4(value.rgb+(1-support)*emission,
                                      LENS_EMISSION_PARTITION-reflection_coverage);
                        value.rgb=support*emission;
#endif
                    }
#endif
                }
#if PRISM
                glass[band]=value[band];
                if(band==1u)glass.w=value.w;
#if REFRACTION_PSR
                if(band_guide[band].z>0)confidence=min(confidence,value.w);
#endif
#else
                glass=value;
#endif
            }
#endif
        }
#if PRISM && REFRACTION_PSR && !START_REFLECTION
        if(s.m.glass>0&&LIMITS.y!=0&&VIEW_ID!=15u){
            float3 stochastic=float3(band_signal[0].r,band_signal[1].g,band_signal[2].b);
            if(spectral_guide_agrees_h(band_receiver[1],band_guide[1],band_receiver[0],band_guide[0])&&
               spectral_guide_agrees_h(band_receiver[1],band_guide[1],band_receiver[2],band_guide[2])){
                guide=band_guide[1];
                guided=float4(stochastic,band_signal[1].w);
                glass.w=confidence;
            }else if(psr_interface_h(s,info)){
                // H47. One NRD signal cannot describe different spectral
                // endpoints. Leave this transmission out of that signal.
                glass.rgb+=stochastic;
                guided.w=UNFILTERED_SPECTRAL_TRANSMISSION;
            }else if(any(float3(band_signal[0].w,band_signal[1].w,band_signal[2].w)<0)){
                guided=float4(stochastic,-1);
            }
        }
#endif
    }
#if REFRACTION_PSR
#if START_REFLECTION
    if(s.m.glass==0){
#elif CONTINUE_GLASS
    if((LIMITS.w&4u)==0||s.m.glass>0){
#else
    {
#endif
    psr_out[p]=guided;
    psr_out[p+uint2(0,SIZE.y)]=guide;
    }
#endif
#if RECORD_REFRACTION_RECEIVER
    coverage_receivers_out[p]=coverage_receiver;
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
