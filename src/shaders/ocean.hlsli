// The refracted ray can reach a visible surface even when the original
// camera pixel contains only sky. Search along the bent ray independently
// of the opaque silhouette. The same depth and pixel tests apply to every
// material, including parts of a mesh crossing the waterline.
float4 transmitted(Params cfg,IMAGE img,IMAGE depth,float3 origin,float3 dir){
    float4 start=TRANSFORM(cfg.camera,float4(origin,1));
    float4 delta=TRANSFORM(cfg.camera,float4(dir,0));
    float lo=0.0f;
    for(int i=0;i<18;i++){
        float hi=min(48.0f,1.5f*lo+0.017f);
        float4 q=start+delta*hi;
        if(q.w<=0.0f||q.z<=0.0f||q.z>=q.w)break;
        float2 uv=q.xy/q.w*float2(0.5f,-0.5f)+0.5f;
        if(any(uv<0.0f)||any(uv>=1.0f))break;
        int2 at=int2(uv*cfg.extent.xy);
        float4 z=FETCH(depth,at);
        if(z.a>0.0f&&unpack_z(z)<=q.z/q.w){
            // Refine the first crossing. At a foreground discontinuity the
            // depth test alone can select a point far in front of the ray.
            for(int j=0;j<5;j++){
                float t=(lo+hi)*0.5f;
                float4 h=start+delta*t;
                int2 p=int2((h.xy/h.w*float2(0.5f,-0.5f)+0.5f)*cfg.extent.xy);
                if(outside(p,cfg))break;
                float4 m=FETCH(depth,p);
                if(m.a>0.0f&&unpack_z(m)<=h.z/h.w){hi=t;at=p;z=m;}
                else lo=t;
            }
            float3 offset=point_at(at,cfg,z)-origin;
            float dist=dot(offset,dir);
            float tolerance=2.0f*(start.w+delta.w*hi)/cfg.extent.y+(hi-lo);
            if(offset.y<0.0f&&dist>0.0f&&dist<=48.0f&&length(offset-dir*hi)<=tolerance)
                return float4(FETCH(img,at).rgb,dist);
            break;
        }
        lo=hi;
    }
    // A miss has no measured bottom distance. Treat it as open water.
    return float4(0,0,0,1.e30f);
}
float4 water_view(int2 p,Params cfg,float3 ray,float4 z,IMAGE img,IMAGE depth,IMAGE sky,IMAGE waves,IMAGE volume_map){
    float3 eye=cfg.eye.xyz;
    float cosine=-ray.y;
    float opaque=z.a>0.0f?length(point_at(p,cfg,z)-eye):1e12f;
    float3 crossing=wave_crossing(waves,cfg.sea,eye,ray,cfg.extent.y,opaque);
    float hit=crossing.x,footprint=crossing.y,amplitude=crossing.z;
    if(hit<=0.0f)return float4(0,0,0,0);
    float3 world=eye+ray*hit;
    float stretch=min(3.0f,rsqrt(max(cosine,0.004f)));
    float2 major=ray.xz*(0.25f*footprint*(stretch-1.0f));
    WaveTap water_tap=wave_filtered(waves,world.xz,footprint,major);
    float4 field=water_tap.field;
    float3 n=wave_normal(field,amplitude);
    float nv=saturate(dot(n,-ray));
    float3 refl=reflect(ray,n);
    refl.y=abs(refl.y);
float3 reflected=sky_at(cfg,sky,refl);
    // Unpolarized dielectric Fresnel, eta_air / eta_water.
    float eta=AIR_TO_WATER;
    float fresnel=air_water_fresnel(nv);
float3 water_tint=sky_at(cfg,sky,float3(0,1,0));
        float3 through=refract(ray,n,eta);
float4 bottom=transmitted(cfg,img,depth,world,through);
    float3 water=water_transmission(water_tint,bottom.rgb,cfg.absorption.rgb,bottom.w);
    float foam=sea_foam(waves,world.xz,field.w,amplitude,footprint);
    float3 color=water_interface_radiance(water_tint,water,reflected,fresnel,foam);
    // Blend the distant water and sky before extinction. Blending a clear
    // horizon over fogged water used to cut a bright band out of the mist.
    float3 horizon=sky_at(cfg,sky,water_horizon_direction(ray));
    color=MIX(horizon,color,water_horizon_weight(cosine));
    if(cfg.strength.w>0.0f||cfg.volume.z>0.0f)color=height_fog(cfg,volume_map,p,ray,hit,color,sky);
    return float4(min(color,65504.0f),1);
}

// Absorption ends at the first submerged hit or the air interface. Within
// Snell's window the environment is refracted. Beyond it the ray remains
// underwater by total internal reflection.
float4 submerged_view(int2 p,Params cfg,float3 ray,float4 z,IMAGE img,IMAGE sky,IMAGE waves){
    float3 up=sky_at(cfg,sky,float3(0,1,0));
float3 source=up;
    float3 body=source*float3(0.006f,0.095f,0.112f);
    float depth=cfg.sea.x-cfg.eye.y;
    float path=z.a>0.0f?length(point_at(p,cfg,z)-cfg.eye.xyz):1e12f;
    float3 light=z.a>0.0f?FETCH(img,p).rgb:body;
    if(ray.y>0.00001f && depth<ray.y*path){
        path=depth/ray.y;
        float3 x=cfg.eye.xyz+ray*path;
        float4 field=wave_at(waves,x.xz,path/(cfg.extent.y*sqrt(ray.y)));
        float3 n=-wave_normal(field,smoothstep(0.01f,0.12f,ray.y));
        float3 through=refract(ray,n,1.333f);
        float ct=-dot(through,n);
        light=body;
        if(ct>0.0f && dot(ray,n)<0.0f){
            float ci=-dot(ray,n);
            float rs=(1.333f*ci-ct)/(1.333f*ci+ct),rp=(ci-1.333f*ct)/(ci+1.333f*ct);
            light=MIX(sky_at(cfg,sky,through),body,0.5f*(rs*rs+rp*rp));
        }
    }
    return float4(min(MIX(body,light,exp(-cfg.absorption.rgb*path)),65504.0f),1);
}
