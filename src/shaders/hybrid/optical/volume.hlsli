// Homogeneous in-scattering along an optical segment (D82, D101, D102).
// Adapted from Tileink's pre-rebuild volume integrator. The volume uses
// geometric visibility and a copy of the enclosing medium stack.
float3 volume_visibility_h(TiMedia media,float3 origin,float3 direction,float distance,
                           uint2 from,uint2 endpoint,float3 departure){
    float3 tr=1;
    [loop]for(uint i=0u;i<=LIMITS.y;++i){
        TiHit h;
        uint inside=media.depth>0u?media.ids[ti_media_top(media.depth)]:~0u;
        bool found=ti_trace_from(origin,direction,0,distance,255u,from,inside,h,departure);
        bool end=!found||h.t>=distance||all(uint2(h.obj,h.prim)==endpoint);
        if(media.depth>0u)tr*=ti_beer(ti_volume(media),end?distance:h.t,true);
        if(end)return tr;
        if(i==LIMITS.y||!any(tr>0))return 0;

        ti_resolve_geometry(h,direction,true);
        Patch s=decode_hit(h,-direction,0);
        if(s.m.depth<=0||s.m.glass<=0||s.m.metal>=1||s.m.rough>=.08||
           (s.m.flags&SURFACE_OPEN)!=0)return 0;
        float3 pass_through=s.m.albedo*((1-s.m.metal)*s.m.glass);
        if((s.m.flags&SURFACE_SHEET)==0){
            // A straight light connection can cross a matched boundary.
            TiInterface face=ti_boundary(media,h.obj,(s.m.flags&SURFACE_FRONT)!=0,s.m.ior,true);
            if(face.from_ior!=face.to_ior||!ti_cross(media,face,h.obj))return 0;
        }else{
            float cosine=saturate(abs(dot(s.m.n,direction)));
            float transmitted;
            float f=ti_glass_fresnel(cosine,ti_current_ior(media)/s.m.ior,transmitted);
            pass_through*=(1-f)/(1+f);
        }
        tr*=pass_through;
        from=s.primitive;
        departure=s.ng;
        origin=h.position;
        distance-=h.t;
    }
    return 0;
}

// D82. A uniform or truncated free-flight proposal covers the interval.
// For a sampled point on a local light, mix in the equiangular proposal.
float2 volume_distance_h(float len,float rate,float3 d,float3 delta,bool finite_light,float u,bool angle){
    float center=dot(d,delta);
    float radial=length(delta-center*d);
    float axis=radial>0?radial:1;
    float a=atan2(-center,axis),b=atan2(len-center,axis);
    bool local=finite_light&&radial>0&&b>a;
    bool deep=rate*len>1;
    float mass=deep?1-exp(-rate*len):1;
    float t;
    if(local&&angle)t=center+radial*tan(lerp(a,b,u));
    else t=deep?-log(max(1.e-35,1-u*mass))/rate:u*len;
    t=clamp(t,0,len);
    float pdf=deep?rate*exp(-rate*t)/mass:rcp(len);
    if(local)pdf=.5*(pdf+radial/((b-a)*(radial*radial+(t-center)*(t-center))));
    return float2(t,pdf);
}

float volume_next_h(inout uint seed){
    seed+=0x9e3779b9u;
    return uniform_h(seed);
}
float2 volume_square_h(inout uint seed){
    float x=volume_next_h(seed);
    float y=volume_next_h(seed);
    return float2(x,y);
}
struct VolumeLightH {
    uint index,kind;
    float2 square;
    float inverse;
};
TiEmitterRay volume_ray_h(VolumeLightH light,float3 pos,bool evaluate){
    if(light.index==~0u)return key_emitter_h(light.square);
    TiEmitterRay ray=ti_light_ray(light.index,light.kind,pos,light.square-.5,evaluate);
#if TI_POINT_PROGRAM
    if(evaluate&&light.kind==6u)ray.emission=ti_program_sky(ray.direction,ray.emission);
#endif
    return ray;
}

// D102. Restrict the camera-ray interval to the support of a punctual spot.
// The exponential attenuation is still measured from the original origin.
float2 volume_span_h(VolumeLightH light,float3 d,float3 delta,float len){
    float2 full=float2(0,len);
    if(light.kind!=2u)return full;
    float3 shape=TI_LOAD(emitters,ti_emitter_at(light.index,3)).xyz;
    if(shape.x>0||shape.z>0)return full;
    float4 cone=TI_LOAD(emitters,ti_emitter_at(light.index,2));
    float center=dot(delta,d);
    float3 radial=center*d-delta;
    float distance=length(radial);
    if(!(distance>0))return full;
    float2 axis=float2(dot(radial/distance,cone.xyz),dot(d,cone.xyz));
    float disc=dot(axis,axis)-cone.w*cone.w;
    if(disc<=0)return 0;
    float mid=atan2(axis.y,axis.x),width=atan2(sqrt(disc),cone.w);
    float lo=atan2(-center,distance),hi=atan2(len-center,distance);
    if(!(hi>lo))return full;
    float a=max(lo,mid-width),b=min(hi,mid+width);
    if(b<=a)return 0;
    return clamp(float2(a>lo?center+distance*tan(a):0,b<hi?center+distance*tan(b):len),0,len);
}

float3 volume_direct_h(TiMedia media,TiVolume fog,float3 origin,float3 direction,float len,
                       float u,float ticket,inout uint seed){
    float3 sum=0;
    [loop]for(uint source=0u;source<2u;++source){
        bool key=source==0u;
        // The baked solar disk is already present in the full secondary sky.
        if(key?KEY_COLOR.w!=1.:LAMPS.x==0u)continue;
        VolumeLightH light;
        light.square=volume_square_h(seed);
        light.inverse=1;
        light.index=~0u;
        light.kind=0u;
        if(!key){
            light.index=ti_static_draw(light_distribution,LAMPS.x,ticket,light.inverse);
            light.kind=uint(TI_LOAD(emitters,ti_emitter_at(light.index,0)).w);
        }
        // Reuse the same area sample at every point on this segment. A pilot
        // on the dark side of the emitter must leave support for the interval.
        TiEmitterRay pilot=volume_ray_h(light,origin,false);
        bool local=pilot.distance_to_light>0&&pilot.distance_to_light<INF_H;
        float3 delta=local?pilot.direction*pilot.distance_to_light:0;
        float2 span=local?volume_span_h(light,direction,delta,len):float2(0,len);
        bool angle=volume_next_h(seed)<.5;
        if(span.y<=span.x)continue;
        float2 draw=volume_distance_h(span.y-span.x,fog.rate,direction,delta-direction*span.x,local,u,angle);
        float t=span.x+draw.x;
        float3 x=origin+t*direction;
        TiEmitterRay ray=volume_ray_h(light,x,true);
        if(ray.distance_to_light<=0||ray.cone<=0||draw.y<=0||!any(ray.emission>0))continue;
        float inverse=ray.density>0?rcp(ray.density):light.kind==0u?1:
            rcp(max(1.e-20,ray.distance_to_light*ray.distance_to_light));
        float3 tr=volume_visibility_h(media,x,ray.direction,ray.distance_to_light,~0u,ray.endpoint,0);
        sum+=tr*ti_beer(fog,t,true)*ray.emission*(light.inverse*inverse*ray.cone/draw.y);
    }
    return sum;
}

// D101. Sum orders by sampling prefixes conditional on a scatter before the
// next surface. Unscattered transmission is integrated separately by Beer.
float3 volume_scatter_h(TiMedia media,TiVolume fog,float3 origin,float3 direction,float len,uint seed,uint orders){
    if(!(len>0&&fog.rate>0)||!any(fog.albedo>0))return 0;
    const uint samples=16u;
    float3 sum=0;
    uint walk=mix_h(seed^0xb54405efu);
    float shift=volume_next_h(seed);
    [loop]for(uint i=0u;i<samples;++i){
        float u=(i+volume_next_h(seed))/samples;
        // Stratify distances and permute the discrete light CDF dimension
        // with a shifted base-two radical inverse (D102).
        float ticket=frac(shift+(float(reversebits(i)>>9u)+.5)*exp2(-23.));
        float3 weight=1,pos=origin,dir=direction;
        float limit=len;
        uint state=seed;
        [loop]for(uint j=0u;j<orders;++j){
            sum+=weight*volume_direct_h(media,fog,pos,dir,limit,u,ticket,state);
            if(j==0u)seed=state;
            if(j+1u>=orders)break;

            float2 flight=volume_distance_h(limit,fog.rate,dir,0,false,volume_next_h(walk),false);
            weight*=ti_beer(fog,flight.x,true)*fog.albedo*(fog.rate/flight.y);
            if(!any(weight>0))break;
            pos+=flight.x*dir;
            dir=ti_phase_direction(volume_square_h(walk));
            // The first boundary or opaque surface bounds the next prefix.
            TiHit h;
            uint inside=media.ids[ti_media_top(media.depth)];
            limit=ti_trace_from(pos,dir,0,INF_H,255u,~0u,inside,h)?h.t:INF_H;
            if(!(limit>0))break;
            u=volume_next_h(walk);
            ticket=volume_next_h(walk);
            state=mix_h(walk^0x51925c7bu);
        }
    }
    return sum*fog.albedo*(fog.rate/(4*PI_H*samples));
}
