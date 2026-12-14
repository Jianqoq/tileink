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
float4 water_view(int2 p,Params cfg,float3 ray,float4 z,IMAGE img,IMAGE depth,IMAGE normals,IMAGE sky,IMAGE shadows,IMAGE waves,IMAGE mirror){
    float3 eye=cfg.eye.xyz;
    float cosine=-ray.y;
    float mean_t=(eye.y-cfg.sea.x)/max(cosine,1e-6f);
    float opaque=z.a>0.0f?length(point_at(p,cfg,z)-eye):1e12f;
    if(opaque<mean_t && (mean_t-opaque)*cosine>max(1.0f,cfg.sea.z*0.35f))return float4(0,0,0,0);
    // Infinite projected surface. Refine the mean-plane crossing against
    // the low and middle bands, reducing height variation near the horizon.
    // The footprint stretches toward the horizon. Use its geometric
    // mean so unresolved wave bands fade instead of aliasing as foam.
    float footprint=mean_t/(max(cfg.extent.y,1.0f)*sqrt(max(cosine,0.004f)));
    float amplitude=smoothstep(0.004f,0.045f,cosine);
    float hit=mean_t;
    if(amplitude>0.0f && footprint<5.0f){
        for(int k=0;k<5;k++){
            float2 pos=eye.xz+ray.xz*hit;
            float height=wave_band(waves,pos,0).x+wave_band(waves,pos,1).x;
            float residual=hit-mean_t+height*amplitude/cosine;
            hit=max(0.0f,hit-residual*0.6f);
        }
    }
    if(opaque<=hit)return float4(0,0,0,0);
    float3 world=eye+ray*hit;
    float4 field=wave_at(waves,world.xz,footprint);
    float3 n=normalize(float3(-field.y,1.0f,-field.z));
    n=normalize(MIX(float3(0,1,0),n,amplitude));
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
    // Unpolarized dielectric Fresnel, eta_air / eta_water.
    float eta=1.0f/1.333f;
    float ct=sqrt(1.0f-eta*eta*(1.0f-nv*nv));
    float rs=(eta*nv-ct)/(eta*nv+ct),rp=(nv-eta*ct)/(nv+eta*ct);
    float fresnel=0.5f*(rs*rs+rp*rp);
    float3 light=cfg.light.xyz;
    float nl=saturate(dot(n,light));
    float shadow=sun_visibility(cfg,world,shadows,true);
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
    float glint=exp(-deviation/(rough*rough))/(6.2831853f*rough*rough);
    float3 color=MIX(water,reflected+direct*glint*nl,fresnel);
    float breaking=1.0f-smoothstep(0.13f,0.54f,field.w);
    float edge=1.0f-smoothstep(0.0f,0.7f,(opaque-hit)*max(cosine,0.3f));
    float fleck=MIX(wave_band(waves,world.xz+cfg.sea.y*0.09f,2).w,1.0f,smoothstep(0.02f,0.12f,footprint));
    float foam=saturate(breaking+edge*saturate(1.55f-1.1f*fleck))*amplitude;
    color=MIX(color,illumination*0.8f,foam);
    if(cfg.strength.w>0.0f)color=atmosphere(cfg,world,color,shadows,0.5f);
    float3 horizon=sky_at(cfg,sky,normalize(float3(ray.x,0.0001f,ray.z)));
    return float4(min(MIX(horizon,color,smoothstep(0.0f,0.022f,cosine)),65504.0f),1);
}
