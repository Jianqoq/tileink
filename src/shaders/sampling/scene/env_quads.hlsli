// Each square covers 4*pi / side^2 steradians. The diamond at the
// centre is the +Y hemisphere. Longitude zero faces +X, as in the HDRI.
#define TI_SKY_QUADS 1
#define TI_ENV_SIDE 1024u
#define TI_ENV_ROOT_SPLITS 20u
#define TI_ENV_LOCAL_SPLITS 12u
#define TI_ENV_LEAVES (1u+3u*TI_ENV_LOCAL_SPLITS)
#define TI_ENV_COUNT ((16u+3u*TI_ENV_ROOT_SPLITS)*TI_ENV_LEAVES)
uint2 ti_env_origin(uint side){
    return side==TI_ENV_SIDE ? uint2(0,0) : uint2(TI_ENV_SIDE, TI_ENV_SIDE-2u*side);
}
float3 ti_env_direction(float2 uv){
    float2 a=2.0f*uv-1.0f;
    float2 b=abs(a);
    float band=1.0f-(b.x+b.y);
    float r=1.0f-abs(band);
    float phi=0.7853981633974483f*(1.0f+(b.y-b.x)/max(r,1e-20f));
    float radius=r*sqrt(max(0.0f,2.0f-r*r));
    float y=1.0f-r*r;
    return float3(cos(phi)*(a.x<0?-radius:radius),band<0?-y:y,sin(phi)*(a.y<0?-radius:radius));
}
float2 ti_env_square(float3 v){
    float2 d=abs(v.xz);
    float t=any(d>0)?atan2(d.y,d.x)*0.6366197723675813f:0;
    float2 p=float2(1-t,t)*sqrt(saturate(1-abs(v.y)));
    if(v.y<0)p=1-p.yx;
    return saturate(0.5f+p*float2(v.x<0?-0.5f:0.5f,v.z<0?-0.5f:0.5f));
}
