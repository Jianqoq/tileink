// March against submerged opaque geometry. Never sample a foreground
// silhouette above the surface or pull an offscreen object into the water.
float4 transmitted(Params cfg,IMAGE img,IMAGE depth,float3 origin,float3 dir,float max_path){
    float prior=0.0f;
    for(int i=1;i<=16;i++){
        float u=float(i)/16.0f;
        float path=u*u*max_path;
        float4 q=TRANSFORM(cfg.camera,float4(origin+dir*path,1));
        if(q.w<=0.0f)break;
        int2 at=int2((q.xy/q.w*float2(0.5f,-0.5f)+0.5f)*cfg.extent.xy);
        if(outside(at,cfg))break;
        float4 z=FETCH(depth,at);
        if(z.a>0.0f && unpack_z(z)<=q.z/q.w){
            float3 hit=point_at(at,cfg,z);
            float dist=dot(hit-origin,dir);
            if(hit.y<origin.y && dist>0.0f && dist>=prior-0.12f){
                return float4(FETCH(img,at).rgb,dist);
            }
        }
        prior=path;
    }
    // A miss has no measured bottom distance. Treat it as open water
    // instead of attenuating a black sample over the short search interval.
    return float4(0,0,0,48);
}
// Projection is exact on still water. On waves use a finite look-ahead
// for parallax, then prefer an actual screen-space hit when available.
float3 planar_at(Params cfg,IMAGE mirror,float3 aim,float3 fallback){
    aim.y=2.0f*cfg.sea.x-aim.y;
    float4 h=TRANSFORM(cfg.camera,float4(aim,1));
    if(h.w<=0.0f)return fallback;
    float2 uv=h.xy/h.w*float2(0.5f,-0.5f)+0.5f;
    if(any(uv<0.0f)||any(uv>1.0f))return fallback;
    float2 xy=uv*cfg.extent.xy-0.5f;
    int2 base=int2(floor(xy));
    float2 f=xy-floor(xy);
    float3 result=float3(0,0,0);
    for(int j=0;j<4;j++){
        int2 offset=int2(j&1,j>>1);
        int2 q=clamp(base+offset,int2(0,0),int2(cfg.extent.xy)-1);
        float4 tap=FETCH(mirror,q);
        float2 w=1.0f-abs(f-float2(offset));
        result+=MIX(fallback,exp2(tap.rgb*16.0f)-1.0f,tap.a)*(w.x*w.y);
    }
    return result;
}
float4 water_view(int2 p,Params cfg,float3 ray,float4 z,IMAGE img,IMAGE depth,IMAGE normals,IMAGE sky,IMAGE shadows,IMAGE waves,IMAGE mirror,IMAGE rays,IMAGE volume_map){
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
    Params diffuse_cfg=cfg;
    diffuse_cfg.sky.y=0.0f;
    float3 reflected=sky_at(diffuse_cfg,sky,refl);
    if(cfg.strength.x>0.0f)reflected=planar_at(cfg,mirror,world+refl*max(2.0f,0.75f*hit),reflected);
    if(cfg.strength.y>0.0f && hit<400.0f){
        float4 screen=trace_specular(cfg,img,depth,normals,world,refl,n);
        reflected=MIX(reflected,screen.rgb,screen.w*cfg.strength.y);
    }
    // Replace only measured hits. A ray miss keeps the reflected sky or
    // planar fallback. REBLUR stores YCoCg with normalized hit distance.
    uint mask=uint(cfg.rays.z);
    int2 stride=int2(0,int(cfg.extent.y));
    if((mask&2u)!=0u){
        float4 sample_ray=FETCH(rays,p+stride*int((mask>>2)&1u));
        if(cfg.rays.w>0.0f){
            float t=sample_ray.x-sample_ray.z;
            float3 radiance=max(float3(t+sample_ray.y,sample_ray.x+sample_ray.z,t-sample_ray.y),float3(0,0,0));
            reflected=reflected*saturate(sample_ray.w)+radiance;
        }else if(sample_ray.w>0.0f)reflected=sample_ray.rgb;
    }
    // Unpolarized dielectric Fresnel, eta_air / eta_water.
    float eta=1.0f/1.333f;
    float ct=sqrt(1.0f-eta*eta*(1.0f-nv*nv));
    float rs=(eta*nv-ct)/(eta*nv+ct),rp=(nv-eta*ct)/(nv+eta*ct);
    float fresnel=0.5f*(rs*rs+rp*rp);
    float3 light=cfg.light.xyz;
    float nl=saturate(dot(n,light));
    float shadow;
    if((mask&1u)!=0u){
        shadow=FETCH(rays,p+stride*(int((mask>>2)&1u)+int((mask>>1)&1u))).x;
        if(cfg.rays.w>0.0f)shadow*=shadow;
    }else shadow=1.0f;
    float3 direct=cfg.energy.xyz*shadow;
    float3 sky_fill=sky_at(cfg,sky,float3(0,1,0));
    float3 illumination=sky_fill+direct*(nl/3.14159265f);
    // Beer-Lambert beam attenuation and the single-scattering source
    // integrated along the water path. A deep ray asymptotes to body colour.
    float4 bottom=float4(0,0,0,48);
    if(opaque-hit<64.0f){
        float3 through=refract(ray,n,eta);
        bottom=transmitted(cfg,img,depth,world,through,min(48.0f,1.0f+1.6f*(opaque-hit)));
    }
    float3 trans=exp(-cfg.absorption.rgb*bottom.w);
    float3 body=illumination*float3(0.006f,0.095f,0.112f);
    float3 water=MIX(body,bottom.rgb,trans);
    // Filter unresolved slope variance into the solar glint. The visible
    // disk already exists in the sky, so filter it separately from skylight.
    float rough=0.045f+0.10f*smoothstep(0.025f,0.6f,footprint);
    float deviation=1.0f-saturate(dot(refl,light));
    float variance=rough*rough+min(0.04f,2.0f*water_tap.variance*amplitude*amplitude);
    float glint=exp(-deviation/variance)/(6.2831853f*variance);
    float3 color=MIX(water,reflected+direct*glint*nl,fresnel);
    float breaking=1.0f-smoothstep(0.13f,0.54f,field.w);
    // Vertical separation measures the shoreline, independent of viewing
    // angle. Modulate its footprint with the advected short-wave Jacobian.
    float shallows=(opaque-hit)*cosine;
    // Modulate the breaker strip by local compression and wave height.
    // Keep its footprint continuous at a grazing shoreline.
    float runup=amplitude*clamp(0.7f*field.x+0.16f*(1.0f-field.w),-0.22f,0.42f);
    float edge=1.0f-smoothstep(0.02f,0.72f+runup+min(0.15f,footprint),shallows);
    float wake=0.0f;
    for(int i=0;i<4;i++){
        float4 boat=cfg.wakes[i];
        float speed2=dot(boat.zw,boat.zw);
        if(speed2<0.04f)continue;
        float speed=sqrt(speed2);
        float2 dir=boat.zw/speed;
        float2 offset=boat.xy-world.xz;
        float along=dot(offset,dir);
        float tail=1.0f-smoothstep(0.0f,min(60.0f,speed*3.5f),along);
        if(along<=0.0f||tail<=0.0f)continue;
        float side=abs(dot(offset,float2(-dir.y,dir.x)));
        float width=0.45f+along*0.354f;
        float crest=(side-width+0.12f*sin(4.0f*along-6.0f*cfg.sea.y))/(0.22f+width*0.12f);
        float churn=0.55f*(1.0f-smoothstep(0.0f,width,side));
        wake=max(wake,tail*smoothstep(0.2f,4.0f,speed)*(exp(-crest*crest)+churn));
    }
    // A moving crest rolls foam up the bank. Fade the finest advected
    // Jacobian before it aliases, and skip this read on open water.
    edge*=1.0f-0.32f*smoothstep(0.0f,0.5f,shallows)*smoothstep(0.85f,1.15f,field.w);
    float fleck=1.0f;
    if(edge+wake>0.0f && footprint<0.12f)
        fleck=MIX(wave_band(waves,world.xz+cfg.sea.y*0.09f,2).w,1.0f,smoothstep(0.015f,0.12f,footprint));
    float froth=saturate(1.95f-1.25f*fleck);
    float foam=saturate(breaking+edge*froth+wake*froth)*amplitude;
    color=MIX(color,illumination*0.8f,foam);
    // Blend the distant water and sky before extinction. Blending a clear
    // horizon over fogged water used to cut a bright band out of the mist.
    float3 horizon=sky_at(cfg,sky,normalize(float3(ray.x,0.0001f,ray.z)));
    color=MIX(horizon,color,smoothstep(0.0f,0.022f,cosine));
    if(cfg.strength.w>0.0f||cfg.volume.z>0.0f)color=height_fog(cfg,volume_map,p,ray,hit,color,sky,shadows,0.5f);
    return float4(min(color,65504.0f),1);
}

// Absorption ends at the first submerged hit or the air interface. Within
// Snell's window the environment is refracted. Beyond it the ray remains
// underwater by total internal reflection.
float4 submerged_view(int2 p,Params cfg,float3 ray,float4 z,IMAGE img,IMAGE sky,IMAGE waves){
    float3 up=sky_at(cfg,sky,float3(0,1,0));
    float3 source=up+cfg.energy.rgb*(saturate(cfg.light.y)/3.14159265f);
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
