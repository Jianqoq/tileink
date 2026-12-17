// Balance direct samples with actual BSDF hits. The light tree selects
// an emitter for next-event estimation only. A BSDF ray sees every emitter,
// even when the light tree drew another leaf. Joint MIS includes the
// same BVH leaf probability in both weights, never in radiance itself.
float3 ti_environment(float3 direction){
    if(TI_RAW(0).x==0u)return 0;
    uint w,h;
    sky.GetDimensions(w,h);
    return TI_LOAD(sky,ti_sky_pixel(direction,w-1u,h)).rgb;
}
float3 ti_mesh_emission(TiHit h,float3 dir,float pdf,bool atom,float3 receiver,float3 n,out bool registered){
    registered=false;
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
struct TiConnection {
    TiEmitterRay ray;
    float weight,mass;
    uint id;
};
TiConnection ti_connect(TiHit h,bool volume,bool transmit,uint2 p,uint depth,uint index){
    TiConnection c=(TiConnection)0;
    if(settings.region.z==0u)return c;
    float2 u=ti_path_sample(p,settings.layout_info.x,depth,index);
    float2 uv=ti_path_sample(p,settings.layout_info.y,depth,index);
    float weight;
    uint key=ti_light_bvh(h.position,h.normal,u,weight);
    uint kind=uint(TI_LOAD(emitters,ti_emitter_at(key,0)).w);
    c.mass=TI_RAW(17).x!=0u?rcp(weight):1;
    c.id=uint(TI_LOAD(emitters,ti_emitter_at(key,4)).x);
    c.ray=ti_light_ray(key,kind,h.position,uv-0.5f);
    // Only transmission can contribute from behind the geometric face.
    // Do not trace a shadow ray for an exactly zero integrand.
    if(c.ray.distance_to_light>0 && (volume||transmit||dot(h.normal,c.ray.direction)>0)){
        uint2 face=volume?uint2(~0u,~0u):uint2(h.obj,h.prim);
        c.weight=weight*ti_light_visibility(h.position,face,c.ray);
    }
    return c;
}
float3 ti_incident(TiConnection c,float pdf,TiVolume v){
    TiEmitterRay r=c.ray;
    float w=r.density>0?ti_power(r.density*c.mass,pdf)/r.density:
        (r.distance_to_light>3e38f?1:rcp(r.distance_to_light*r.distance_to_light));
    return r.emission*(w*c.weight*r.cone*ti_profile(c.id,-r.direction))*ti_beer(v,r.distance_to_light,true);
}
