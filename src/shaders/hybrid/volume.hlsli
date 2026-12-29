// Homogeneous scattering on the actual camera/optical segment.
// PBRT, Hillaire, Kulla & Fajardo (D82). The shadow ray has its own
// stack. Only straight connections cross index-matched closed boundaries.
#if HY_VOLUME
float3 hy_volume_visibility(TiMedia media,float3 o,TiEmitterRay r,uint2 from,float3 departure) {
    float3 tr=1;
    float remaining=r.distance_to_light;
    [loop]for(uint i=0u;;++i) {
        TiHit hit;
        bool found=ti_trace_from(o,r.direction,0,remaining,settings.layout_info.z,from,~0u,hit,departure);
        bool end=!found || hit.t>=remaining || all(uint2(hit.obj,hit.prim)==r.endpoint);
        if(media.depth>0u)tr*=ti_beer(ti_volume(media),end?remaining:hit.t,true);
        if(end)return tr;
        if(i>=TI_RAW(20u).w || !any(tr>0))return 0;
#if !TI_RESOLVE_AT_MATERIAL
        ti_resolve_geometry(hit,r.direction,true);
#endif
        HySurface m=hy_decode(hit,-r.direction,false,0);
        if(m.live<=0 || m.transmit<=0 || m.metal==1 || m.rough>=0.08f)return 0;
        float3 t=m.color*((1-m.metal)*m.transmit);
        if((m.boundary&6u)==2u) {
            TiInterface edge=hy_boundary(media,hit.obj,m);
            if(edge.from_ior!=edge.to_ior || !ti_cross(media,edge,hit.obj))return 0;
        }else if((m.boundary&6u)==0u){
            float cosT;
            float f=ti_glass_fresnel(saturate(abs(dot(m.n,r.direction))),ti_current_ior(media)/m.eta,cosT);
            t*=(1-f)/(1+f);
        }else return 0;
        tr*=t;
        o=hit.position;
        remaining-=hit.t;
        from=uint2(hit.obj,hit.prim);
        departure=m.g;
    }
}

// A stratified draw in optical depth retains support for every segment.
// For local emitters mix this with an equiangular PDF about the emitter.
// The mixture PDF, not the PDF of the chosen branch, scales radiance.
float2 hy_volume_distance(float lengthInMedium,float rate,float3 d,float3 delta,bool finiteLight,
                          float u,bool byAngle) {
    float center=dot(d,delta);
    float D=length(delta-center*d);
    float axis=D>0?D:1;
    float a=atan2(-center,axis),b=atan2(lengthInMedium-center,axis);
    bool local=finiteLight && D>0 && b>a;
    // Use uniform distance on short paths. On long paths sample the
    // truncated exponential, where 1 - exp(-tau) is well-conditioned.
    bool deep=rate*lengthInMedium>1;
    float mass=deep?1-exp(-rate*lengthInMedium):1;
    float t;
    if(local && byAngle)t=center+D*tan(lerp(a,b,u));
    else t=deep?-log(max(1.e-35f,1-u*mass))/rate:u*lengthInMedium;
    t=clamp(t,0,lengthInMedium);
    float pdf=deep?rate*exp(-rate*t)/mass:rcp(lengthInMedium);
    if(local)pdf=0.5f*(pdf+D/((b-a)*(D*D+(t-center)*(t-center))));
    return float2(t,pdf);
}

struct HyVolumeLight {
    float4 draw;
    TiEmitterRay distant;
};
HyVolumeLight hy_volume_pick(bool sun,float ticket,inout uint seed) {
    HyVolumeLight light=(HyVolumeLight)0;
    if(sun) {
        light.distant.direction=hy_sun_direction(hy_draw(seed));
        light.distant.distance_to_light=HY_INF;
        light.distant.endpoint=~0u;
        light.distant.emission=HY_RADIANCE;
        light.distant.cone=1;
        light.draw.w=1;
    }else{
#if HY_SAMPLES
        // The global plane has no dependence on the surface normal.
        uint2 q=hy_sample_coord(hy_hash(seed));
        seed+=0x9e3779b9u;
        light.draw=TI_LOAD(hy_proposals,q);
        if(light.draw.x<0){
            light.distant=hy_sample_sky(TI_LOAD(hy_proposals,q+uint2(0,HY_POOL_SIDE)),
                                        TI_LOAD(hy_proposals,q+uint2(0,2u*HY_POOL_SIDE)).xyz);
        }
#else
        float inverse=1;
        uint key=0;
        if(settings.region.z>1u)key=ti_static_draw(light_distribution,settings.region.z,ticket,inverse);
        light.draw=float4(float(key+1u),hy_draw(seed),inverse);
#endif
    }
    return light;
}
TiEmitterRay hy_volume_ray(HyVolumeLight light,float3 pos) {
    if(light.draw.x<=0)return light.distant;
    return ti_replay(light.draw,pos);
}

// D102. For a punctual spot, project its axis into the plane through
// the light and the ray. On this plane the illuminated angular interval
// satisfies a*cos(theta) + b*sin(theta) > cos(outer). The allowed
// half-angle is at most pi/2, so it cannot wrap inside the ray interval.
float2 hy_volume_span(HyVolumeLight light,float3 d,float3 delta,float len) {
    float2 full=float2(0,len);
#if !TI_DISTANT && !TI_DIRECTIONAL_ANALYTICS
    if(light.draw.x<=0)return full;
    uint key=uint(light.draw.x)-1u;
    if(TI_LOAD(emitters,ti_emitter_at(key,0)).w!=2)return full;
    float3 shape=TI_LOAD(emitters,ti_emitter_at(key,3)).xyz;
    // A finite radius or nonzero angular floor can light the outside.
    if(shape.x>0 || shape.z>0)return full;
    float4 cone=TI_LOAD(emitters,ti_emitter_at(key,2));
    float t=dot(delta,d);
    float3 radial=t*d-delta;
    float D=length(radial);
    if(!(D>0))return full;
    float2 axis=float2(dot(radial/D,cone.xyz),dot(d,cone.xyz));
    float disc=dot(axis,axis)-cone.w*cone.w;
    if(disc<=0)return 0;
    float center=atan2(axis.y,axis.x);
    float halfWidth=atan2(sqrt(disc),cone.w);
    float lo=atan2(-t,D),hi=atan2(len-t,D);
    if(!(hi>lo))return full; // Angular separation below float precision.
    float a=max(lo,center-halfWidth),b=min(hi,center+halfWidth);
    if(b<=a)return 0;
    return clamp(float2(a>lo?t+D*tan(a):0,b<hi?t+D*tan(b):len),0,len);
#else
    return full;
#endif
}

// NEE at the last scatter. Draw a fresh distance for the connection,
// independently of the distance used to continue the walk. A directional
// key has no entry in the power table. Integrate it once.
float3 hy_volume_direct(TiMedia media,TiVolume fog,float3 o,float3 d,float len,
                        float u,float ticket,inout uint seed) {
    float3 sum=0;
    [loop]for(uint source=0u;source<2u;source++){
        bool sun=source==0u;
        if(sun?!any(HY_RADIANCE>0):settings.region.z==0u)continue;
        HyVolumeLight light=hy_volume_pick(sun,ticket,seed);
        // The same canonical area sample may face only part of the
        // interval. Never reject the whole segment using the pilot ray.
        TiEmitterRay pilot=hy_volume_ray(light,o);
        bool local=pilot.distance_to_light>0 && pilot.distance_to_light<HY_INF;
        float3 delta=local?pilot.direction*pilot.distance_to_light:0;
        float2 span=local?hy_volume_span(light,d,delta,len):float2(0,len);
        bool byAngle=hy_next(seed)<0.5f;
        if(span.y<=span.x)continue;
        float2 draw=hy_volume_distance(span.y-span.x,fog.rate,d,delta-d*span.x,local,u,byAngle);
        // The PDF covers only the illuminated interval. Extinction still
        // covers the full prefix from the start of this medium segment.
        draw.x+=span.x;
        float3 pos=o+d*draw.x;
        TiEmitterRay r=hy_volume_ray(light,pos);
        float3 flux=hy_incident(r);
        if(draw.y>0 && any(flux>0)){
            float3 tr=hy_volume_visibility(media,pos,r,~0u,0);
            sum+=tr*flux*ti_beer(fog,draw.x,true)*(light.draw.w/draw.y);
        }
    }
    return sum;
}

// D101. Integrate each order on the bounded medium segment. Sample the
// prefix conditional on scattering before the next hit. The unscattered
// camera path already continues separately with its Beer transmittance.
float3 hy_scatter_segment(TiMedia media,TiVolume fog,float3 o,float3 d,float len,uint seed,uint remaining) {
    if(!(len>0 && fog.rate>0) || !any(fog.albedo>0))return 0;
    const uint samples=16u;
    float3 sum=0;
    uint count=TI_RAW(0u).w==0u?1u:max(1u,remaining);
    uint walkSeed=hy_hash(seed^0xb54405efu);
    float shift=hy_next(seed);
    [loop]for(uint i=0u;i<samples;i++){
        float u=(float(i)+hy_next(seed))/samples;
        // The light and distance dimensions need a joint distribution.
        // A shifted radical inverse distributes a light's contiguous CDF
        // interval across the ray instead of one consecutive run (D102).
        float ticket=frac(shift+ti_unit(reversebits(i)));
        float3 weight=1,pos=o,dir=d;
        float limit=len;
        uint state=seed;
        [loop]for(uint j=0u;j<count;++j){
            sum+=weight*hy_volume_direct(media,fog,pos,dir,limit,u,ticket,state);
            if(j==0u)seed=state;
            if(j+1u>=count)break;
            // The isotropic phase function and its direction PDF cancel.
            float2 flight=hy_volume_distance(limit,fog.rate,dir,0,false,hy_next(walkSeed),false);
            weight*=ti_beer(fog,flight.x,true)*fog.albedo*(fog.rate/flight.y);
            if(!any(weight>0))break;
            pos+=dir*flight.x;
            dir=ti_phase_direction(hy_draw(walkSeed));
            TiHit hit;
            limit=ti_trace_from(pos,dir,0,HY_INF,8u,~0u,~0u,hit)?hit.t:HY_INF;
            if(!(limit>0))break;
            u=hy_next(walkSeed);
            ticket=hy_next(walkSeed);
            state=hy_hash(walkSeed^0x51925c7bu);
        }
    }
    return sum*(fog.rate/(4*HY_PI*samples))*fog.albedo;
}

// Direct lighting on a receiver inside the fog must be attenuated over
// the incident segment too. Maintain the same Lambert/GGX factorization.
float3 hy_volume_surface(TiMedia media,TiHit hit,HySurface m,float3 v,inout uint seed,
                         bool connect,out float3 irradiance) {
    irradiance=0;
    float3 spec=0;
    [loop]for(uint source=0u;source<2u;source++) {
        bool sun=source==0u;
        if(sun?!any(HY_RADIANCE>0):settings.region.z==0u)continue;
        float ticket=hy_next(seed);
        HyVolumeLight light=hy_volume_pick(sun,ticket,seed);
        TiEmitterRay r=hy_volume_ray(light,hit.position);
        if(!(r.distance_to_light>0))continue;
        float3 unit;
        float3 glossy=hy_emitter_lobes(m,v,r,!connect,unit);
        if(!any(unit+glossy>0))continue;
        float3 tr=light.draw.w*hy_volume_visibility(media,hit.position,r,uint2(hit.obj,hit.prim),m.g);
        irradiance+=unit*tr;
        spec+=glossy*tr;
    }
    return hy_diffuse(m)*irradiance+spec;
}
#endif
