// The optional NVIDIA RTXGI bridge learns the non-emissive suffix at the
// first indirect diffuse hit, following Müller et al. (2021).
void hy_trace_nrc_sample(uint2 p) {
    nrc_records[p]=0;
    HySurface receiver=hy_load(gbuf,p);
    if(receiver.live<=0 || receiver.transmit>0 || !any(hy_diffuse(receiver)>0)){
        TI_STORE(p,float4(0,0,0,0));
        return;
    }
    float3 origin=TI_LOAD(receivers,hy_plane(p,3u)).xyz;
    uint2 source=uint2(TI_LOAD(receivers,hy_plane(p,1u)).xy);
    uint rng=hy_seed(p,0x8ca02747u);
    float2 u=hy_draw(rng);
    float3 d=hy_cone(receiver.n,sqrt(1-u.y),u.x);
    TiHit hit;
    if(dot(receiver.g,d)<=0 || !hy_closest(origin,d,source,receiver.g,hit)){
        TI_STORE(p,float4(0,0,0,0));
        return;
    }
    float distance=hit.t;
    float2 cone=ti_advance_cone(ti_camera_cone(origin),distance,0,1);
    HySurface m=hy_decode(hit,-d,false,cone.x);
    float3 v=hy_unit(HY_CAMERA-origin,receiver.n);
    float3 weight=hy_matte_weight(receiver,dot(receiver.n,v));
    float3 sum=0,beta=weight;
    uint bounces=gi_options.Load(0u);
    if(m.live>0 && m.transmit==0 && m.back==0 && m.rough>=0.25f && all(beta>0) && any(hy_diffuse(m)>0)){
        uint2 cell=p/8u;
        bool train=all(p==ti_nrc_seed(cell,HY_SIZE,HY_FRAME));
        if(train || gi_options.Load(4u)!=0u){
            nrc_records[p]=float4(hit.position,train?-m.rough:m.rough);
            nrc_records[hy_plane(p,1u)]=float4(ti_nrc_dir(m.n),ti_nrc_dir(-d),ti_nrc_rgb(hy_diffuse(m)),0);
            nrc_records[hy_plane(p,2u)]=float4(beta,distance);
            if(train)nrc_records[hy_plane(cell,3u)]=0;
            else bounces=0;
        }
    }
    [loop]for(uint k=0u;k<bounces;++k){
        float3 albedo=hy_diffuse(m);
        if(m.live<=0 || m.transmit>0 || !any(albedo>0))break;
        float3 irradiance;
        hy_sample_light(m,hit.position,-d,uint2(hit.obj,hit.prim),rng,false,irradiance);
        sum+=beta*albedo*irradiance;
        if(k+1u==bounces)break;
        beta*=albedo*hy_matte_weight(m,saturate(dot(m.n,-d)));
        u=hy_draw(rng);
        d=hy_cone(m.n,sqrt(1-u.y),u.x);
        TiHit next;
        if(dot(m.g,d)<=0 || !hy_closest(hit.position,d,uint2(hit.obj,hit.prim),m.g,next))break;
        hit=next;
        cone=ti_advance_cone(cone,hit.t,0,1);
        m=hy_decode(hit,-d,false,cone.x);
    }
    TI_STORE(p,float4(hy_clean(sum),distance));
}

void hy_trace_nrc(uint2 p) {
#if HY_NRC_CHECKERBOARD
    uint2 selected=hy_nrc_checker_pixel(p);
    if(selected.x<HY_SIZE.x)hy_trace_nrc_sample(selected);
    uint2 omitted=uint2(selected.x^1u,selected.y);
    if(omitted.x>=HY_SIZE.x)return;
    // Keep every original training seed. The raw composition outside the
    // NRD range still requires its own full-rate sample.
    if(all(omitted==ti_nrc_seed(omitted/8u,HY_SIZE,HY_FRAME))
        || hy_load(gbuf,omitted).depth>=HY_NRD_RANGE) {
        hy_trace_nrc_sample(omitted);
    }else{
        nrc_records[omitted]=0;
        TI_STORE(omitted,0);
    }
#else
    hy_trace_nrc_sample(p);
#endif
}
