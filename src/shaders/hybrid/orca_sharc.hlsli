// Greenberg's ORCA seeds cache the suffix at the first diffuse indirect hit.
// SHaRC carries demodulated diffuse radiance across frames and can terminate
// later segments. The same seed path updates both caches.
uint4 hy_cache_raw(uint index) {
    uint4 plan=gi_options.Load4(0);
    if(index==18u)return uint4(0u,0u,plan.x,plan.y);
    if(index==22u)return uint4(plan.zw,0u,0u);
    if(index==2u)return asuint(float4(HY_CAMERA,0));
    return 0;
}

#undef TI_RAW
#define TI_RAW(i) hy_cache_raw(i)
/* TI_FRAME_CACHE_SHARED */
#undef TI_RAW
#define TI_RAW(i) raw_data.Load4(16u*(i))

uint2 hy_seed_cell(uint2 p) {
    uint2 plan=gi_options.Load2(8u);
    uint row=((p.y+1u)*plan.y-1u)/HY_SIZE.y;
    uint extra=plan.x%plan.y;
    uint columns=plan.x/plan.y+((row+1u)*extra)/plan.y-(row*extra)/plan.y;
    return uint2(((p.x+1u)*columns-1u)/HY_SIZE.x,row);
}

float4 hy_trace_cached_diffuse(uint2 p) {
    HySurface receiver=hy_load(gbuf,p);
    if(receiver.live<=0 || receiver.transmit>0 || !any(hy_diffuse(receiver)>0))return 0;
    float3 origin=TI_LOAD(receivers,hy_plane(p,3u)).xyz;
    uint2 source=uint2(TI_LOAD(receivers,hy_plane(p,1u)).xy);
    uint rng=hy_seed(p,0x8ca02747u);
    float2 u=hy_draw(rng);
    float3 d=hy_cone(receiver.n,sqrt(1-u.y),u.x);
    TiHit hit;
    if(dot(receiver.g,d)<=0 || !hy_closest(origin,d,source,receiver.g,hit))return 0;
    float distance=hit.t;
    float2 cone=ti_advance_cone(ti_camera_cone(origin),distance,0,1);
    HySurface m=hy_decode(hit,-d,false,cone.x);
    uint bounces=gi_options.Load(16u);
    float3 sum=0,throughput=1;
#if TI_FRAME_SEED
    TiRcUpdate update=ti_rc_begin();
    TiFrameVertex seed=(TiFrameVertex)0;
#endif
    [loop]for(uint bounce=0u;bounce<bounces;++bounce){
        float3 albedo=hy_diffuse(m);
        if(m.live<=0 || m.transmit>0 || !any(albedo>0))break;
        float3 tint=max(albedo,0.05f);
        uint material=ti_pcg(hit.obj^ti_pcg(m.row));
        uint level=ti_rc_level(hit.position);
        uint2 key=ti_rc_surface(hit.position,m.g,level);
        float side=ti_rc_side(level);
        float3 suffix;
        // The previous event was cosine-weighted diffuse. Its angular
        // support exceeds the cell once this segment clears the diagonal.
        // Keep the independent texture cone narrow for material evaluation.
        if(bounce>0u && hit.t>1.732051f*side &&
           ti_sharc_lookup(ti_rc_find(key),suffix)){
#if TI_FRAME_SEED
            ti_rc_contribute(update,suffix*tint);
#else
            sum+=throughput*suffix*tint;
#endif
            break;
        }
#if TI_FRAME_SEED
        if(bounce==0u){
            seed.position=hit.position;
            seed.normal=m.g;
            seed.material=material;
            seed.throughput=tint;
        }
        update.current=ti_rc_insert(key);
        update.arrival=tint;
#else
        if(bounce==0u && ti_frame_lookup(hit.position,m.g,material,suffix)){
            sum+=suffix*tint;
            break;
        }
#endif
        float3 irradiance;
        hy_sample_light(m,hit.position,-d,uint2(hit.obj,hit.prim),rng,false,irradiance);
        float3 direct=albedo*irradiance;
        float3 reflectance=albedo*hy_matte_weight(m,saturate(dot(m.n,-d)));
#if TI_FRAME_SEED
        ti_rc_contribute(update,direct);
        ti_rc_advance(update,reflectance);
#else
        sum+=throughput*direct;
        throughput*=reflectance;
#endif
        if(bounce+1u==bounces)break;
        u=hy_draw(rng);
        d=hy_cone(m.n,sqrt(1-u.y),u.x);
        TiHit next;
        if(dot(m.g,d)<=0 || !hy_closest(hit.position,d,uint2(hit.obj,hit.prim),m.g,next))break;
        hit=next;
        cone=ti_advance_cone(cone,hit.t,0,1);
        m=hy_decode(hit,-d,false,cone.x);
    }
#if TI_FRAME_SEED
    ti_rc_measure(update.meter);
    sum=update.sum;
    if(any(seed.throughput>0))ti_frame_insert(seed,sum);
#endif
    float3 v=hy_unit(HY_CAMERA-origin,receiver.n);
    return float4(hy_clean(sum*hy_matte_weight(receiver,dot(receiver.n,v))),distance);
}

void hy_orca_sharc(uint2 p) {
#if TI_FRAME_SEED
    uint2 pixel=p;
    if(ti_frame_pixel(pixel))TI_STORE(p,hy_trace_cached_diffuse(pixel));
    else TI_STORE(p,float4(0,0,0,0));
#else
    uint2 ray=p;
    float4 result=ti_frame_pixel(ray)?hy_trace_cached_diffuse(p):TI_LOAD(orca_seeds,hy_seed_cell(p));
    TI_STORE(p,result);
#endif
}
