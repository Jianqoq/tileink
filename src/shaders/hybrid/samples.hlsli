// A resolved panorama cell fits in a negative, finite normal float.
// Positive entries remain one-based emitter indices. The canonical pair
// and inverse selection probability are independent of the receiver.
float hy_sky_key(uint2 cell) {
    return -asfloat(0x3f800000u+cell.x+(cell.y<<14u));
}

#if HY_PREPARE
// Proxy for resampling only. All receivers replay the actual source sample
// and its PDF at their own position, with their own material and visibility.
groupshared float4 hy_light_hint[64];
groupshared float4 hy_choices[64];
float4 hy_finite_hint(uint key,uint kind,float2 uv,float power) {
    float3 pos=TI_LOAD(emitters,ti_emitter_at(key,1)).xyz;
    if(kind==0u)return float4(-pos,power);
    float4 u=TI_LOAD(emitters,ti_emitter_at(key,2));
    float3 area=0;
    if(kind>=3u){
        float4 v=TI_LOAD(emitters,ti_emitter_at(key,3));
        float2 c=uv-0.5f;
        area=cross(u.xyz,v.xyz);
        if(kind!=3u){
            c=sqrt(uv.x)*float2(1-uv.y,uv.y)-1.0f/3.0f;
            area*=0.5f;
            power*=max(0.015625f,v.w);
        }
        pos+=u.xyz*c.x+v.xyz*c.y;
    }
    float3 d=pos-HY_CAMERA;
    float d2=max(1.e-10f,dot(d,d));
    d*=rsqrt(d2);
    if(kind>=3u){
        float cosine=dot(area,-d);
        power*=kind==5u?abs(cosine):max(0,cosine);
    }else if(kind==2u && dot(-d,u.xyz)<u.w)power=0;
    return float4(d,power/d2);
}
float hy_hint_score(uint index,float3 normal) {
    float4 hint=hy_light_hint[index];
    return clamp(hint.w*saturate(dot(normal,hint.xyz)+0.25f),1.e-9f,1.e24f);
}
// A single group builds proposals for eight normal octants. Each proposal
// mixes a uniform draw with weighted resampling over the SAME candidates.
// Inverting that mixture bounds the multiplier by four, even for a light
// facing away from the camera or hidden behind it.
float3 hy_resample(uint2 p,uint seed,float4 hint) {
    uint lane=(p.x&7u)+8u*(p.y&7u);
    hy_light_hint[lane]=hint;
    GroupMemoryBarrierWithGroupSync();
    float3 normal=(float3((lane&1u)!=0,(lane&2u)!=0,(lane&4u)!=0)*2-1)*rsqrt(3.0f);
    const uint count=32u;
    const float uniformPart=0.25f;
    uint selected=0;
    float total=0;
    [unroll]for(uint i=0u;i<count;i++){
        uint k=(lane*3u+i*7u)&63u;
        float score=hy_hint_score(k,normal);
        total+=score;
        if(hy_next(seed)*total<score)selected=k;
    }
    if(hy_next(seed)<uniformPart)
        selected=(lane*3u+uint(hy_next(seed)*float(count))*7u)&63u;
    float relative=float(count)*hy_hint_score(selected,normal)/total;
    float correction=rcp(uniformPart+(1-uniformPart)*relative);
    return float3((p&~7u)+uint2(selected&7u,selected>>3u),correction);
}
void hy_samples(uint2 p) {
    uint j=p.x+p.y*HY_POOL_SIDE;
    uint frame=hy_hash(HY_FRAME)^settings.options.x;
    uint seed=hy_hash(hy_hash(j)^frame^0x89b67bf1u);
    // One stratum per lane, with a shared random rotation per 64 draws.
    // Every draw individually has the global proposal distribution.
    uint rotation=hy_hash((j>>6u)^frame);
    float ticket=frac((float(j&63u)+hy_next(seed))/64.0f+hy_next(rotation));
    float inverse;
    uint key=ti_static_draw(light_distribution,settings.region.z,ticket,inverse);
    float4 source=TI_LOAD(emitters,ti_emitter_at(key,0));
    uint kind=uint(source.w);
    float4 hint;
    float2 uv=kind==0u?float2(0.5f,0.5f):hy_draw(seed);
    float id=float(key+1u);
    if(kind==6u) {
        float2 u=(uv-0.5f)+0.5f;
        uint2 cell=ti_sky_pick(u);
        id=hy_sky_key(cell);
        float3 direction,rgb;
        float density;
        ti_sky_at(u,cell,direction,rgb,density);
        TI_STORE(p+uint2(0,HY_POOL_SIDE),float4(direction,density));
        TI_STORE(p+uint2(0,2u*HY_POOL_SIDE),float4(rgb,0));
        hint=float4(direction,ti_luma(rgb)*inverse/max(1.e-8f,density));
    }else{
        hint=hy_finite_hint(key,kind,uv,ti_luma(source.xyz)*inverse);
    }
    TI_STORE(p,float4(id,uv,inverse));
    uint rng=hy_hash(j^hy_hash(frame^0xd823b83bu));
    // hy_resample synchronizes the whole tile before choosing a lane.
    // Make the finite-light draw directly replayable. Panorama draws
    // address the selected lane's resolved direction and radiance.
    hy_choices[(p.x&7u)+8u*(p.y&7u)]=float4(id,uv,inverse);
    float3 secondary=hy_resample(p,rng,hint);
    uint2 local=uint2(secondary.xy)&7u;
    float4 draw=hy_choices[local.x+8u*local.y];
    if(draw.x<0)draw.yz=secondary.xy;
    draw.w*=secondary.z;
    TI_STORE(p+uint2(0,3u*HY_POOL_SIDE),draw);
}
#elif HY_SAMPLES
uint2 hy_sample_coord(uint hash) {
    uint j=hash>>16u;
    return uint2(j%HY_POOL_SIDE,j/HY_POOL_SIDE);
}
TiEmitterRay hy_sample_sky(float4 direction,float3 emission) {
    TiEmitterRay r=(TiEmitterRay)0;
    r.endpoint=~0u;
    r.distance_to_light=HY_INF;
    r.cone=1;
    r.direction=direction.xyz;
    r.density=direction.w;
    r.emission=emission;
    return r;
}
#endif
