// The atlas uses the same base rect, transform and sampler words as
// forward shading. Filter linear values, including at repeat seams.
int path_wrap(int i,int n,int mode){
    if(mode==0)return clamp(i,0,n-1);
    int period=mode==1?n:2*n;
    int x=((i%period)+period)%period;
    return x<n?x:period-1-x;
}
float4 path_map(SCENE_ARGS uint slot,float2 uv,bool srgb){
    int4 r=int4(DATA(objects,slot));
    if(r.z==0)return float4(1,1,1,1);
    float4 shift=DATA(objects,slot+1u),sampler_data=DATA(objects,slot+2u);
    uv*=sampler_data.xy;
    float2 loc=shift.xy+float2(shift.z*uv.x-shift.w*uv.y,shift.w*uv.x+shift.z*uv.y);
    int flags=int(sampler_data.w);
    int width=int(cfg.hi.y);
    bool nearest=flags%18>=9;
    float2 xy=loc*float2(r.zw)-(nearest?0.0f:0.5f);
    float2 t=xy-floor(xy);
    float4 sum=float4(0,0,0,0);
    for(int i=0;i<(nearest?1:4);i++){
        int2 offset=int2(i&1,i>>1);
        int2 pos=int2(floor(xy))+offset;
        int x=path_wrap(pos.x,r.z,flags%3);
        int y=path_wrap(pos.y,r.w,(flags/3)%3);
        int at=r.x+width*r.y+x+y*r.z;
        float4 c=FETCH(atlas,int2(at%width,at/width));
        if(srgb){
            float3 high=pow((c.rgb+0.055f)/1.055f,float3(2.4f,2.4f,2.4f));
            c.rgb=c.rgb/12.92f+(high-c.rgb/12.92f)*step(float3(0.04045f,0.04045f,0.04045f),c.rgb);
        }
        float2 weight=1.0f-abs(t-float2(offset));
        sum+=c*(nearest?1.0f:weight.x*weight.y);
    }
    return sum;
}
float3 barycentric(RayHit h){return float3(1.0f-h.bary.x-h.bary.y,h.bary);}
uint3 path_vertices(SCENE_ARGS uint face){
    return uint3(BITS(DATA(faces,face).w),BITS(DATA(faces,face+1u).w),BITS(DATA(faces,face+2u).w));
}
float4 path_field(SCENE_ARGS uint3 ids,float3 w,uint field){
    return DATA(attrs,ids.x+field)*w.x+DATA(attrs,ids.y+field)*w.y+DATA(attrs,ids.z+field)*w.z;
}
float2 path_uv(SCENE_ARGS uint3 ids,float3 w,uint slot){
    uint channel=uint(DATA(objects,slot+2u).z);
    float4 uv=path_field(SCENE_PASS ids,w,1u+channel/2u);
    return (channel&1u)==0u?uv.xy:uv.zw;
}
RayHit optical_hit(SCENE_ARGS float3 o,float3 d,float limit,bool shadow){
    if(cfg.hi.y==0.0f)return closest_hit(SCENE_PASS o,d,limit,shadow);
    float progress=0.0f;
    for(uint layer=0u;layer<32u;layer++){
        RayHit h=closest_hit(SCENE_PASS o+d*progress,d,limit-progress,false);
        h.t+=progress;
        if(h.material==0u)return h;
        float4 cut=DATA(objects,h.material+7u);
        if(cut.x<0.0f)return h;
        float3 w=barycentric(h);
        uint3 ids=path_vertices(SCENE_PASS h.face);
        float2 uv=path_uv(SCENE_PASS ids,w,h.material+8u);
        float alpha=cut.w>0.0f?path_field(SCENE_PASS ids,w,3u).a:1.0f;
        if(path_map(SCENE_PASS h.material+8u,uv,false).a*cut.y*alpha>=cut.x)return h;
        progress=h.t+max(cfg.hi.x,1.5e-6f*h.t);
        if(progress>=limit)break;
    }
    RayHit miss;
    miss.material=0u;miss.t=limit;miss.n=float3(0,0,0);miss.entering=0u;miss.face=0u;miss.bary=float2(0,0);
    return miss;
}
struct SurfaceSample{
    float3 n;float3 base;float3 diffuse;float3 emission;float4 optics;float transmission;
};
SurfaceSample sample_surface(SCENE_ARGS RayHit h){
    uint k=h.material;
    uint3 ids=path_vertices(SCENE_PASS h.face);
    float3 w=barycentric(h);
    bool extended=DATA(objects,k+7u).w>0.0f;
    float3 color=extended?path_field(SCENE_PASS ids,w,3u).rgb:float3(1,1,1);
    float3 n=path_field(SCENE_PASS ids,w,0u).xyz;
    if(dot(n,n)>1.e-16f)n=normalize(n);
    float4 params=DATA(objects,k+5u),spec=DATA(objects,k+6u);
    if(DATA(objects,k+14u).z>0.0f){
        float4 tangent=extended?path_field(SCENE_PASS ids,w,4u):float4(0,0,0,0);
        if(dot(tangent.xyz,tangent.xyz)<1.e-12f){
            float2 a=path_uv(SCENE_PASS ids,float3(1,0,0),k+14u);
            float2 u=path_uv(SCENE_PASS ids,float3(0,1,0),k+14u)-a;
            float2 v=path_uv(SCENE_PASS ids,float3(0,0,1),k+14u)-a;
            float det=u.x*v.y-u.y*v.x;
            if(abs(det)>1.e-10f)
                tangent=float4((DATA(faces,h.face+1u).xyz*v.y-DATA(faces,h.face+2u).xyz*u.y)/det,sign(det));
        }
        float3 axis=tangent.xyz-n*dot(tangent.xyz,n);
        if(dot(axis,axis)>1.e-12f){
            float2 uv=path_uv(SCENE_PASS ids,w,k+14u);
            float3 normal_map=path_map(SCENE_PASS k+14u,uv,false).xyz*2.0f-1.0f;
            float3 t=normalize(axis);
            n=n*normal_map.z+params.z*(t*normal_map.x+cross(n,t)*(sign(tangent.w)*normal_map.y));
        }
    }
    float3 world=n.x*DATA(objects,k-3u).xyz+n.y*DATA(objects,k-2u).xyz+n.z*DATA(objects,k-1u).xyz;
    SurfaceSample s;
    s.n=dot(world,world)>1.e-16f?normalize(world):h.n;
    if(dot(s.n,h.n)<0.0f)s.n=-s.n;
    s.base=color*path_map(SCENE_PASS k+8u,path_uv(SCENE_PASS ids,w,k+8u),true).rgb;
    s.emission=path_map(SCENE_PASS k+17u,path_uv(SCENE_PASS ids,w,k+17u),true).rgb;
    float4 mr=path_map(SCENE_PASS k+11u,path_uv(SCENE_PASS ids,w,k+11u),params.w==2.0f);
    float4 tint=DATA(objects,k+2u);
    float metal=params.w==2.0f?0.0f:params.x*mr.b;
    float rough=params.w==2.0f?1.0f-(1.0f-params.y)*mr.a:params.y*mr.g;
    float r=(tint.w-1.0f)/(tint.w+1.0f);
    float3 f0=spec.rgb*spec.a*(params.w==2.0f?mr.rgb:float3(r*r,r*r,r*r));
    s.optics=float4((1.0f-metal)*saturate(f0)+metal*tint.rgb*s.base,rough==0.0f?0.0f:max(rough*rough,0.001f));
    s.diffuse=tint.rgb*s.base*(1.0f-metal);
    s.transmission=DATA(objects,k+7u).z*(1.0f-metal);
    if(params.w==1.0f){
        s.emission=s.base;s.optics=float4(0,0,0,0);s.diffuse=float3(0,0,0);s.transmission=0.0f;
    }
    return s;
}
