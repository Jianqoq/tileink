// Balance direct samples with actual BSDF hits. The light tree selects
// an emitter for next-event estimation only. A BSDF ray sees every emitter,
// even when the light tree drew another leaf. Joint MIS includes the
// same BVH leaf probability in both weights, never in radiance itself.
float3 ti_environment(float3 direction){
    if(TI_RAW(0).x==0u)return 0;
    return TI_LOAD(sky,ti_sky_pixel(direction,settings.sky_extent.x,settings.sky_extent.y)).rgb;
}
float3 ti_mesh_emission(TiHit h,float3 dir,float pdf,bool atom,float3 receiver,float3 n,out bool registered){
    registered=false;
#if TI_SKY_ONLY || TI_DISTANT
    // No mesh is registered in the emitter list. The caller still adds
    // local material emission for every unregistered hit.
    return 0;
#else
    uint4 info=TI_RAW(1);
    uint lo=0u,hi=info.w;
    while(lo<hi){
        uint mid=(lo+hi)/2u;
        uint4 range=TI_RAW(info.z+mid);
        if(range.x<h.obj)lo=mid+1u;
        else if(range.x>h.obj)hi=mid;
        else{
            if(h.prim>=range.z)return 0;
            registered=true;
            uint k=range.y+h.prim;
            float4 e=TI_LOAD(emitters,ti_emitter_at(k,0));
            float3 u=TI_LOAD(emitters,ti_emitter_at(k,2)).xyz;
            float3 v=TI_LOAD(emitters,ti_emitter_at(k,3)).xyz;
            float projected=-dot(dir,cross(u,v))*0.5f;
            if(e.w==5)projected=abs(projected);
            if(projected<=0)return 0;
            return e.rgb*ti_coverage(h.obj,h.prim,h.uv,false)*(atom?1:ti_power(pdf,ti_source_mass(k,receiver,n)*h.t*h.t/projected));
        }
    }
    return 0;
#endif
}
// Analytic panels are absent from the TLAS. Trace the complementary ray
// against their compact index list without reselecting a random emitter.
float3 ti_panels(float3 pos,float3 n,float3 dir,float distance,float pdf,bool atom,TiVolume medium){
    uint4 info=TI_RAW(3);
    float3 sum=0;
    [loop]for(uint i=0;i<info.z;i++){
        uint key=TI_RAW(info.y+i).x;
        float t;float2 uv;
        float density=ti_emitter_pdf(key,3u,pos,dir,t,uv);
        if(t>0 && t<distance)
            sum+=TI_LOAD(emitters,ti_emitter_at(key,0)).rgb*ti_beer(medium,t,false)*(atom?1:ti_power(pdf,density*ti_source_mass(key,pos,n)));
    }
    return sum;
}
// Reuse the decoded thin-sheet flag for light selection and the
// matching escape weight. A separate shadow queue has no material here.
#if (TI_RESTIR_PT && TI_DISTANT_PATH && TI_ROUGH_BASE && TI_BASE_MAP_ONLY) || ((defined(__spirv__) || TI_LOCAL_SUN_SPLIT || TI_FILTER_SUFFIX) && TI_SINGLE_SUN && TI_NO_GLASS && !TI_SHADOW_ONLY)
#define TI_DECODED_AXIS 1
#endif
// The same proposal axis must be reconstructible in the shadow queue
// without resampling textures. A transmitting palette can illuminate both
// sides. Never discard rear-facing light clusters for such receivers.
float3 ti_proposal_axis(TiHit h,bool volume){
#if TI_STANDARD && TI_NO_TRANSMISSION && TI_SURFACE_ONLY
    // The palette guarantees zero transmission on both material rows.
    // Neither the draw nor the complementary hit needs another lookup.
    return h.normal;
#else
    if(TI_RAW(17).x==0)return h.normal;
    if(volume)return 0;
    uint row=objects.Load(88+80*h.obj);
    #if !TI_FUSED_RR_CAMERA
    if(row>=TI_ROWS(0).y)return h.normal;
#endif
    if(read_image(0,int2(8,row)).z>0 || read_image(0,int2(10,row)).w>0)return 0;
    return h.normal;
#endif
}
float ti_sky_mixture(float3 d,float3 axis,float pdf,bool miss=false){
#if TI_CDF_TREE
    return pdf;
#else
    if(TI_RAW(17).x==0 || !any(axis!=0))return pdf;
    // The compute producer contracts this cosine differently on a BSDF
    // miss and a direct sky draw. Keep their respective FP32 orders.
#if TI_ORDERED_MATH && !TI_SIGNALS
    float cosine=miss?ti_rg_incidence(d,axis):dot(d,axis);
#else
    float cosine=dot(d,axis);
#endif
    return lerp(pdf,saturate(cosine)*0.31830988618f,asfloat(TI_RAW(22).z));
#endif
}
TiEmitterRay ti_environment_draw(uint key,float2 u,float3 axis){
    TiEmitterRay r;
    float mix_cos=asfloat(TI_RAW(22).z);
    if(u.x<mix_cos){
        float s,c;
        sincos(6.28318530718f*u.y,s,c);
        float3 t=ti_axis(axis);
        r=(TiEmitterRay)0;
        r.endpoint=uint2(~0u,~0u);
        float radius2=u.x/max(mix_cos,1e-20f);
        r.direction=sqrt(radius2)*(c*t+s*cross(axis,t))+sqrt(saturate(1-radius2))*axis;
        r.emission=ti_environment(r.direction);
        r.distance_to_light=3.402823466e38f;
        r.cone=1;
        r.density=ti_sky_density(r.direction);
    }else{
        u.x=(u.x-mix_cos)/(1-mix_cos);
        r=ti_light_ray(key,6u,float3(0,0,0),u-0.5f);
    }
    r.density=ti_sky_mixture(r.direction,axis,r.density);
    return r;
}
#if TI_DAYLIGHT && TI_DEFERRED
// Light-tree sorting preserves emitter order for a pair of distant lights.
// Project the sky's mean luminance direction and its isotropic remainder
// onto the receiver. The actual sample still uses the full HDR map.
float ti_daylight_sky_mass(TiHit hit){
    float4 sky=asfloat(TI_RAW(24));
    float sun=ti_node_score(2u,hit.position,hit.normal);
#if TI_ORDERED_MATH
    float projected=ti_rg_incidence(hit.normal,sky.xyz);
#else
    float projected=dot(hit.normal,sky.xyz);
#endif
    float diffuse=TI_LOAD(light_tree,ti_node_at(3u,1)).w*(sky.w+max(0.0f,projected));
    // Retain support when the directional approximation misses a light.
    return 0.025f+0.95f*((sun+diffuse)>0?diffuse/(sun+diffuse):0.5f);
}
#endif
// The same direct-light proposal also weights an escaping BSDF sample.
// Keep its sidedness even when a per-face material overrides the instance.
#define TI_KEEP_AXIS (TI_FUSED_RR_CAMERA && TI_STANDARD && TI_SURFACE_ONLY && !TI_DEFERRED && !TI_INLINE_PATH)
struct TiConnection {
    TiEmitterRay ray;
    float weight,mass;
    // Competing direct sky probability on a continuation miss.
    // Zero uses the tree except for an explicit projected probability.
    // Negative reserves the connection for the sun.
    float sky_mass;
#if TI_KEEP_AXIS
    bool two_sided;
#endif
    uint id;
#if TI_RESTIR_PT
    uint key;
#endif
};
TiConnection ti_propose_at(TiHit h,bool volume,bool transmit,uint2 p,uint depth,uint index,bool exact,bool daylight,uint frame){
    TiConnection c=(TiConnection)0;
    if(settings.region.z==0u)return c;
    float2 uv=ti_path_sample_at(p,settings.layout_info.y,depth,index,frame);
    float weight;
#if TI_DECODED_AXIS
    // Only the base color can be textured. The decoded thin-sheet
    // flag is exactly the transmission test in ti_proposal_axis.
    float3 axis=(TI_RAW(17).x!=0u && transmit)?0:h.normal;
#else
    float3 axis=ti_proposal_axis(h,volume);
#endif
#if TI_KEEP_AXIS
    c.two_sided=!any(axis!=0);
#endif
    uint key=0;
    weight=1;
#if !TI_SINGLE_LIGHT
#if TI_PUNCTUAL
    // If exact lighting leaves only the environment, every draw can
    // sample it. The conditional selection probability is one. Keep the
    // original tree mass in both MIS weights (see the BSDF sky miss).
    bool sky_remaining=exact && TI_RAW(0).x!=0u && TI_RAW(23).z+1u==settings.region.z;
    if(sky_remaining){
        key=settings.region.z-1u;
        c.mass=ti_source_mass(key,h.position,axis);
    }else
#endif
#if TI_DAYLIGHT
    if(daylight && transmit){
        // A diffuse sheet can receive sunlight on either side. Keep
        // this delta sample deterministic and sample sky on the path.
        c.sky_mass=-1;
    }
#if TI_DEFERRED
    else if(daylight){
        // Deferred uses its sky projection for both directions of MIS.
        c.sky_mass=ti_daylight_sky_mass(h);
        key=uint(uv.y<c.sky_mass);
        weight=rcp(key!=0u?c.sky_mass:1.0f-c.sky_mass);
        if(key!=0u)uv.y=min(uv.y*weight,0.99999994f);
    }
#endif
    // Path keeps the independent light-selection dimension for opaque
    // receivers, even if an unrelated sheet opts into sunlight separation.
    else
#endif
    {
        float2 u=ti_path_sample_at(p,settings.layout_info.x,depth,index,frame);
#if TI_PROJECTED_SKY && TI_KEEP_AXIS
        // A delta light cannot be reached by a diffuse BSDF trial. Allocate
        // two trials by projected irradiance, reserving one for continuation.
        // A zero axis means a two-sided receiver.
        float sun=TI_LOAD(light_tree,ti_node_at(2u,1)).w;
        if(any(axis!=0))sun*=saturate(dot(axis,-TI_LOAD(emitters,ti_emitter_at(0u,1)).xyz));
        float sky=TI_LOAD(light_tree,ti_node_at(3u,1)).w*3.14159265359f;
        float delta=saturate(2.0f*sun/max(1e-12f,sun+sky));
        // The continuation can always sample the sky. When the sun needs
        // the entire direct draw, its sky competitor therefore has zero
        // mass. Only the delta light needs a floor at grazing incidence.
        c.sky_mass=min(0.975f,1.0f-delta);
        key=uint(u.y<c.sky_mass);
        weight=rcp(key==1u?c.sky_mass:1.0f-c.sky_mass);
#else
        if(settings.region.z>1u)key=ti_light_bvh(h.position,axis,u,weight);
#endif
    }
#endif
#if TI_SKY_ONLY
    // Keep the original HDRI distribution, rotation, cosine mixture and MIS.
    const uint kind=6u;
#elif TI_PROJECTED_SKY && TI_KEEP_AXIS
    // The projected proposal has exactly two entries in this order.
    // Select the sampler without a dependent read of the emitter table.
    uint kind=key==0u?0u:6u;
#else
    uint kind=uint(TI_LOAD(emitters,ti_emitter_at(key,0)).w);
#endif
#if TI_PUNCTUAL
    // These delta emitters are already integrated exactly. Retain the
    // unconditional BVH probability for all remaining stochastic samples.
    if(exact && kind<3u)return c;
#endif
#if TI_PUNCTUAL && !TI_SINGLE_LIGHT
    if(!sky_remaining)
#endif
        c.mass=TI_RAW(17).x!=0u?rcp(weight):1;
#if TI_RESTIR_PT
    c.key=key;
#endif
#if TI_CONNECTION_PROFILE
    c.id=uint(TI_LOAD(emitters,ti_emitter_at(key,4)).x);
#endif
#if !TI_CDF_TREE
    if(kind==6u && TI_RAW(17).x!=0 && any(axis!=0))
        c.ray=ti_environment_draw(key,uv,axis);
    else
#endif
        c.ray=ti_light_ray(key,kind,h.position,uv-0.5f);
    // Only transmission can contribute from behind the geometric face.
    // Do not trace a shadow ray for an exactly zero integrand.
    if(c.ray.distance_to_light>0 && c.ray.cone>0 && any(c.ray.emission>0) &&
       (volume||transmit||dot(h.normal,c.ray.direction)>0))c.weight=weight;
    return c;
}
TiConnection ti_propose(TiHit h,bool volume,bool transmit,uint2 p,uint depth,uint index,bool exact,bool daylight=false){
    return ti_propose_at(h,volume,transmit,p,depth,index,exact,daylight,settings.region.w);
}
TiConnection ti_connect(TiHit h,bool volume,bool transmit,uint2 p,uint depth,uint index,float3 departure=0){
    TiConnection c=ti_propose(h,volume,transmit,p,depth,index,false);
    if(c.weight>0){
        uint2 face=volume?uint2(~0u,~0u):uint2(h.obj,h.prim);
        c.weight*=ti_light_visibility(h.position,face,c.ray,departure);
    }
    return c;
}
float3 ti_incident(TiConnection c,float pdf,TiVolume v){
    TiEmitterRay r=c.ray;
    float w=r.density>0?ti_power(r.density*c.mass,pdf)/r.density:
        (r.distance_to_light>3e38f?1:rcp(r.distance_to_light*r.distance_to_light));
    float factor=w*c.weight*r.cone;
#if TI_CONNECTION_PROFILE
    factor*=ti_profile(c.id,-r.direction);
#endif
    return r.emission*factor*ti_beer(v,r.distance_to_light,true);
}
