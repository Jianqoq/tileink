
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
#if TRACE_MIRROR || HAS_MIRROR || CLOSED_MEDIA || HY_SHEET_GUIDES
    PathH path=new_path();
    path.org=a.x;
    path.dir=d;
    path.surface=a.primitive;
    ReturnH radiance=follow_h(path,p,37u,1u,pixel_width(a.m.depth),false,true);
    distance=radiance.distance;
    light=radiance.radiance;
#else
    TiHit hit;
    if(closest_h(a,d,hit)){
        distance=hit.t;
        float footprint=pixel_width(a.m.depth);
        Boundary boundary;
        Patch b=decode_hit(hit,-d,footprint,false,boundary);
        filter_probe_hit(b,boundary,hit.t,footprint);
        light=shade_hit(b,p,37u,FRAME_NO,false,false,(TiInterface)0,ti_media(1),false);
    }
#endif
    dst[p]=float4(light,distance);
}
