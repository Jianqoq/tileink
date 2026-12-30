
// Split Radiance Cascades §5. One full ray from the surface, never from
// a probe center inside solid geometry. Deposit is a separate compute pass.
// Directly visible emitters and sky already belong to the direct estimator.
void trace_sample(uint2 p){
    if(position_h(p).w==0){
        dst[p]=0;
        return;
    }
    Patch a=from_screen(p);
    if(!any(diffuse_h(a.m,a.v)>0)){
        dst[p]=0;
        return;
    }
    float3 d=direction_h(p,a.m.n);
    float distance=INF_H;
    float3 light=0;
#if TRACE_MIRROR || HAS_MIRROR || CLOSED_MEDIA || HY_SHEET_GUIDES || PRISM
    PathH path=new_path();
    path.org=a.x;
    path.dir=d;
    path.surface=a.primitive;
#if CAUSTIC_PROBE
    path.beam_chain=(a.m.flags&SURFACE_BEAM_RECEIVER)!=0u&&dot(d,a.ng)>0;
#endif
    float footprint=pixel_width(a.m.depth);
#if PRISM
    // H42. The first segment is common to all bands. Only replay a walk
    // that encountered dispersion, using the same direction and draws.
    uint bands=1u;
    [loop]for(uint i=0u;i<bands;++i){
        uint band=i==0u?1u:(i==1u?0u:2u);
        ReturnH radiance=follow_h(path,p,37u,band,footprint,false,true);
        if(i==0u){
            distance=radiance.distance;
            light=radiance.radiance;
            if(radiance.dispersed)bands=3u;
        }
        light[band]=radiance.radiance[band];
    }
#else
    ReturnH radiance=follow_h(path,p,37u,1u,footprint,false,true);
    distance=radiance.distance;
    light=radiance.radiance;
#endif
#else
    TiHit hit;
    if(closest_h(a,d,hit)){
        distance=hit.t;
        float footprint=pixel_width(a.m.depth);
        Boundary boundary;
        Patch b=decode_hit(hit,-d,footprint,false,boundary);
        float sky_roughness=filter_probe_hit(b,boundary,hit.t,footprint,true);
        light=shade_hit(b,p,37u,FRAME_NO,0,0,false,sky_roughness,(TiInterface)0,ti_media(1),false);
    }
#endif
    dst[p]=float4(light,distance);
}
