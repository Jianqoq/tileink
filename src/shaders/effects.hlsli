// All spatial math uses the jittered camera which wrote the depth buffer.
struct Params{
    float4x4 camera;
    float4x4 inverse_camera;
    float4 eye;
    float4 extent;
    float4 lens;
    float4 strength;
    float4 sky;
    float4 sea;
    float4 absorption;
    float4 volume;
};
/* DISPLAY */
float unpack_z(float4 v){
    return dot(v.rgb,float3(255,65280,16711680))/16777215.0f;
}
float4 ndc_at(int2 p,Params cfg,float4 z){
    float2 uv=(float2(p)+0.5f)/cfg.extent.xy;
    return float4(uv*float2(2,-2)+float2(-1,1),unpack_z(z),1);
}
float3 point_at(int2 p,Params cfg,float4 z){
    float4 h=TRANSFORM(cfg.inverse_camera,ndc_at(p,cfg,z));
    return h.xyz/max(h.w,1e-8f);
}
float view_depth(int2 p,Params cfg,float4 z){
    return 1.0f/max(TRANSFORM(cfg.inverse_camera,ndc_at(p,cfg,z)).w,1e-8f);
}
bool outside(int2 p,Params cfg){return any(p<0)||any(p>=int2(cfg.extent.xy));}
/* ENVIRONMENT */
float3 sky_at(Params cfg,IMAGE sky,float3 dir){
return environment_at(sky,dir)*cfg.sky.z;
}
float3 cloud_background(Params cfg,IMAGE img,int2 p){
    float2 size=cloud_size(img);
    float2 at=(float2(p)+0.5f-cfg.extent.zw)*size/cfg.extent.xy-0.5f;
    int2 lo=int2(floor(at));
    float2 f=at-floor(at);
    int2 a=max(lo,int2(0,0)),b=min(lo+1,int2(size)-1);
    float3 top=MIX(FETCH(img,a).rgb,FETCH(img,int2(b.x,a.y)).rgb,f.x);
    float3 bottom=MIX(FETCH(img,int2(a.x,b.y)).rgb,FETCH(img,b).rgb,f.x);
    return MIX(top,bottom,f.y)*cfg.sky.z;
}
/* HEIGHT FOG */
/* OCEAN */
// Compress only the HDR background. Meshes already carry their authored colors.
float3 scenery_color(float3 hdr){
    float3 x=clamp(hdr,0.0f,64.0f);
    return saturate((x*(2.51f*x+0.03f))/(x*(2.43f*x+0.59f)+0.14f));
}
float4 scatter(int2 p,Params cfg,IMAGE img,IMAGE depth,IMAGE sky,IMAGE waves,IMAGE clouds,IMAGE volume_map){
    float4 c=FETCH(img,p);
    float4 z=FETCH(depth,p);
    if(cfg.sea.w>0.0f){
        float2 ndc=(float2(p)+0.5f)/cfg.extent.xy*float2(2,-2)+float2(-1,1);
        float4 h=TRANSFORM(cfg.inverse_camera,float4(ndc,0.5f,1));
        float3 ray=normalize(h.xyz-cfg.eye.xyz*h.w);
        if(cfg.eye.y<cfg.sea.x)return float4(scenery_color(submerged_view(p,cfg,ray,z,img,sky,waves).rgb),1);
        if(ray.y<0.0f){
            float4 surface=water_view(p,cfg,ray,z,img,depth,sky,waves,volume_map);
            if(surface.a>0.0f)return float4(scenery_color(surface.rgb),surface.a);
        }
    }
    float3 behind=float3(0,0,0);
    if(cfg.sky.x>0.0f && c.a<1.0f){
        float2 ndc=(float2(p)+0.5f)/cfg.extent.xy*float2(2,-2)+float2(-1,1);
        float4 h=TRANSFORM(cfg.inverse_camera,float4(ndc,0.5f,1));
        float3 d=normalize(h.xyz-cfg.eye.xyz*h.w);
        float3 background=cfg.sky.y>1.5f ? cloud_background(cfg,clouds,p) : sky_at(cfg,sky,d);
        // The sky is the far endpoint of the same participating medium.
        // Blend coverage afterwards so a transparent export stays transparent.
        if(cfg.strength.w>0.0f||cfg.volume.z>0.0f)background=height_fog(cfg,volume_map,p,d,FOG_RANGE,background,sky);
        behind=scenery_color(background)*(1.0f-c.a);
    }
    if(z.a==0.0f||c.a<=0.0f)return float4(c.rgb+behind,max(c.a,cfg.sky.x));
    float3 world=point_at(p,cfg,z);
    float3 v=normalize(cfg.eye.xyz-world);
    if(cfg.strength.w>0.0f||cfg.volume.z>0.0f){
        c.rgb=height_fog(cfg,volume_map,p,-v,length(world-cfg.eye.xyz),c.rgb/c.a,sky)*c.a;
    }
    return min(float4(c.rgb+behind,max(c.a,cfg.sky.x)),65504.0f);
}
/* LENS */
