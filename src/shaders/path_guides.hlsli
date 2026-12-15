#ifdef __spirv__
[[vk::image_format("rgba16f")]]
#endif
RWTexture2D<float4> base_color:register(u4);
#ifdef __spirv__
[[vk::image_format("rgba16f")]]
#endif
RWTexture2D<float4> motion:register(u10);
#ifdef __spirv__
#ifdef PATH_RR
[[vk::image_format("rgba16f")]]
#else
[[vk::image_format("rgb10a2")]]
#endif
#endif
RWTexture2D<float4> guide:register(u11);
#ifdef __spirv__
[[vk::image_format("rgba16f")]]
#endif
RWTexture2D<float4> view_z:register(u12);
#ifdef __spirv__
[[vk::image_format("rgba16f")]]
#endif
RWTexture2D<float4> diffuse:register(u13);
#ifdef __spirv__
[[vk::image_format("rgba16f")]]
#endif
RWTexture2D<float4> specular:register(u14);
#ifdef PATH_RR
#ifdef __spirv__
[[vk::image_format("rgba16f")]]
#endif
RWTexture2D<float4> diff_hit:register(u15);
#endif

struct PathGuides {
    bool surface;
    uint motion_row;
    float3 n,albedo,f0,direct,environment,env_diffuse,fraction;
    float roughness,hit;
};

// The BSDF samples a mixture. Attribute the radiance using each lobe's
// contribution, not the random lobe chosen to generate the direction.
float3 diffuse_fraction(float3 base,float3 f0,float3 v,float3 l,float3 value){
    float c=saturate(dot(v,normalize(v+l)));
    float3 kd=(1.0f-f0)*(1.0f-pow(1.0f-c,5.0f));
    return saturate(base*kd*(l.z/3.14159265f)/max(value,1.e-10f));
}
float3 write_guides(uint2 p,float3 world,float3 total,PathGuides g){
    float z=g.surface?clamp(dot(cfg.forward,float4(world,1)),0.0001f,65504.0f):65504.0f;
    // Depth belongs to this view. Project the same material point from
    // the previous pose, independently of camera movement.
    if(g.motion_row!=0u){
        uint k=g.motion_row;
        float4 at=float4(world,1.0f);
        world=float3(dot(DATA(objects,k),at),dot(DATA(objects,k+1u),at),dot(DATA(objects,k+2u),at));
    }
    float4 last=cfg.px*world.x+cfg.py*world.y+cfg.pz*world.z+cfg.pw;
    float2 uv=(float2(p)+0.5f+cfg.offset.xy)/cfg.extent.xy;
    float2 velocity=last.w>0.0f && cfg.offset.z>0.0f?
        clamp(last.xy/last.w*float2(0.5f,-0.5f)+0.5f-uv,-2.0f,2.0f):float2(0,0);
    motion[p]=float4(velocity,0,0);
    view_z[p]=float4(z,0,0,0);
#ifdef PATH_RR
    base_color[p]=float4(g.albedo,1);
    guide[p]=float4(g.n,g.roughness);
    diffuse[p]=float4(g.f0,1);
    specular[p]=float4(min(g.hit,65504.0f),0,0,0);
    diff_hit[p]=float4(min(g.hit,65504.0f),0,0,0);
    return total;
#else
    float3 q=g.n/dot(abs(g.n),float3(1,1,1));
    float r=max(g.roughness,1.5f/512.0f)*(g.n.z<0.0f?-1.0f:1.0f);
    guide[p]=float4(float3(q.x+q.y,q.y-q.x,r)*0.5f+0.5f,0);
    // Exclude directly visible sky, emission, deterministic lights and the
    // analytic sun glint. Only secondary transport needs reconstruction.
    bool valid=g.surface && z<65000.0f;
    float3 noisy=valid?max(total-g.direct,0.0f):float3(0,0,0);
    float3 indirect=min(noisy,g.env_diffuse+max(noisy-g.environment,0.0f)*g.fraction);
    float3 tint=max(g.albedo,0.02f);
    base_color[p]=float4(tint,valid?1.0f:0.0f);
    diffuse[p]=pack_radiance(float4(indirect/tint,g.hit),z,1.0f);
    specular[p]=pack_radiance(float4(noisy-indirect,g.hit),z,g.roughness);
    return valid?g.direct:total;
#endif
}
