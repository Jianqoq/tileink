// Raw rows 0..24 are renderer constants. Rows 25..33 follow the point
// program ABI, so authored programs see exactly the same data as Path.
#define HY_SIZE settings.region.xy
#define HY_FRAME settings.region.w
#define HY_CAMERA asfloat(TI_RAW(2u)).xyz
#define HY_HISTORY (TI_RAW(0u).x != 0u)
#define HY_FILTER_DIFFUSE (TI_RAW(23u).w != 0u)
#define HY_SUN asfloat(TI_RAW(3u))
#define HY_RADIANCE asfloat(TI_RAW(4u)).xyz
#define HY_INF 3.402823466e38f
#define HY_PI 3.141592653589793f
// FilterSettings::rows. The point table follows these fixed-size rows.
#define HY_SHADOW_KERNEL asfloat(TI_RAW(34u))
#define HY_DIRECT_KERNEL asfloat(TI_RAW(35u))
#define HY_AO_KERNEL asfloat(TI_RAW(36u))
#define HY_AO_HALF int(HY_AO_KERNEL.x)
#define HY_SPEC_KERNEL asfloat(TI_RAW(37u))
#define HY_SPEC_WEIGHT asfloat(TI_RAW(38u))
#define HY_NRD_RANGE asfloat(TI_RAW(39u).x)
#define HY_HIT_SCALE asfloat(TI_RAW(39u).yzw)
#define HY_MIN_PENUMBRA asfloat(TI_RAW(40u).x)
#define HY_REPAIR_HITS (TI_RAW(40u).y != 0u)
#define HY_CLASS_GUIDE (TI_RAW(40u).z != 0u)

uint hy_hash(uint n) {
    n ^= n >> 16; n *= 0x7feb352du;
    n ^= n >> 15; n *= 0x846ca68bu;
    return n ^ (n >> 16);
}
uint hy_seed(uint2 p, uint domain) {
    return hy_hash(hy_hash(p.x + HY_SIZE.x*p.y) ^ hy_hash(HY_FRAME) ^ domain ^ settings.options.x);
}
float hy_next(inout uint seed) {
    seed += 0x9e3779b9u;
    return float(hy_hash(seed) >> 8) * (1.0f/16777216.0f);
}
float2 hy_draw(inout uint seed) {
    float x=hy_next(seed);
    return float2(x,hy_next(seed));
}
float3 hy_unit(float3 v, float3 fallback) {
    float d=dot(v,v);
    return d>1e-16f && isfinite(d) ? v*rsqrt(d) : fallback;
}
float3 hy_axis(float3 n) {
    return normalize(cross(abs(n.z)<0.95f?float3(0,0,1):float3(0,1,0),n));
}
float3 hy_cone(float3 n,float cosTheta,float phi) {
    float s,c;
    sincos(2*HY_PI*phi,s,c);
    float3 u=hy_axis(n);
    return n*cosTheta+sqrt(saturate(1-cosTheta*cosTheta))*(u*c+cross(n,u)*s);
}
float3 hy_sun_direction(float2 u) {
    return HY_SUN.w>0 ? hy_cone(HY_SUN.xyz,1-u.x*HY_SUN.w,u.y) : HY_SUN.xyz;
}
uint2 hy_tile(uint2 p, uint k) {
#if HY_TAGGED
    // Five RGBA planes in three columns. Split the final two planes by
    // row so the allocation is exact to within one padded texture row.
    if(k<3u)return p+uint2(k*HY_SIZE.x,0u);
    uint row=p.y+(k-3u)*HY_SIZE.y;
    return uint2(p.x+(row%3u)*HY_SIZE.x,HY_SIZE.y+row/3u);
#else
    return p+uint2(k%3u,k/3u)*HY_SIZE;
#endif
}
uint2 hy_plane(uint2 p, uint k) {
    return p+uint2(0,k*HY_SIZE.y);
}
float4 hy_project(uint base,float3 position) {
    float4 v=float4(position,1);
    return float4(dot(asfloat(TI_RAW(base)),v),dot(asfloat(TI_RAW(base+1u)),v),
                  dot(asfloat(TI_RAW(base+2u)),v),dot(asfloat(TI_RAW(base+3u)),v));
}
float2 hy_pixel(float4 clip) {
    return ((clip.xy/clip.w)*float2(0.5f,-0.5f)+0.5f)*float2(HY_SIZE)-0.5f;
}
// Project a direction (w=0). Translation must not move an infinite sky.
float2 hy_sky_velocity(uint2 p) {
    float2 ndc=(float2(p)+0.5f)/float2(HY_SIZE)*float2(2,-2)+float2(-1,1);
    float4 v=float4(ndc,1,0);
    float4 x=float4(dot(asfloat(TI_RAW(7)),v),dot(asfloat(TI_RAW(8)),v),
                    dot(asfloat(TI_RAW(9)),v),dot(asfloat(TI_RAW(10)),v));
    float3 d=x.xyz-x.w*HY_CAMERA;
    float4 clip=float4(dot(asfloat(TI_RAW(16)).xyz,d),dot(asfloat(TI_RAW(17)).xyz,d),
                       dot(asfloat(TI_RAW(18)).xyz,d),dot(asfloat(TI_RAW(19)).xyz,d));
    return clip.w>0?hy_pixel(clip)-float2(p):float2(HY_INF,HY_INF);
}
bool hy_inside(float2 p) {
    return all(isfinite(p)) && all(p>=-0.5f) && all(p<float2(HY_SIZE)-0.5f);
}
float3 hy_clean(float3 color) {
    return all(isfinite(color))?max(0,color):0;
}
struct HySurface {
    float3 n;
    float depth;
    float3 color;
    float metal;
    float3 f0;
    float rough;
    float3 emission;
    float transmit;
    float3 g;
    float eta;
    float back;
    float row;
    float live;
    float slot;
    uint boundary; // front face, volume, open interface
};
HySurface hy_load(TI_IMAGE image, uint2 p) {
    HySurface m;
    float4 a=TI_LOAD(image,p);
    float4 b=TI_LOAD(image,hy_tile(p,1));
    float4 c=TI_LOAD(image,hy_tile(p,2));
    m.n=a.xyz; m.depth=a.w;
#if HY_COMPACT || HY_TAGGED
    uint tag=asuint(b.w);
    uint row=(tag>>4u)&1023u;
    m.live=float(tag&1u);
    m.boundary=(tag>>1u)&7u;
    m.slot=float((tag>>14u)&0x3fffu);
    m.row=float(row);
#if HY_RESOLVE || HY_RECONSTRUCTED || HY_PREPARE
    m.g=m.n;
#else
    // The primary visibility buffer already holds the geometric normal.
    // History rejection only reads IDs, depth and the shading normal.
    m.g=TI_LOAD(receivers,p).xyz;
#endif
#if HY_COMPACT
    // Only enabled for proven per-material constants.
    float4 prop=asfloat(TI_RAW(HY_TABLE_START+row));
    m.color=b.xyz;
    m.metal=0; m.rough=m.depth>0?saturate(prop.x):0;
    m.eta=max(1,prop.y);
    float f=(m.eta-1)/(m.eta+1);
    m.f0=f*f*saturate(prop.z); m.transmit=m.depth>0?saturate(prop.w):0;
    m.emission=c.rgb; m.back=0;
#else
    float4 d=TI_LOAD(image,hy_tile(p,3));
    m.rough=b.x; m.metal=b.y; m.transmit=b.z;
    m.color=c.rgb; m.back=c.w;
    m.f0=d.rgb; m.eta=d.w;
    m.emission=TI_LOAD(image,hy_tile(p,4)).rgb;
#endif
#else
    float4 d=TI_LOAD(image,hy_tile(p,3));
    float4 e=TI_LOAD(image,hy_tile(p,4));
    float4 f=TI_LOAD(image,hy_tile(p,5));
    m.color=b.xyz; m.metal=b.w;
    m.f0=c.xyz; m.rough=c.w;
    m.emission=d.xyz; m.transmit=d.w;
    m.g=e.xyz; m.eta=e.w;
    m.back=f.x; m.row=f.y; m.live=float(uint(f.z)&1u); m.boundary=uint(f.z)>>1u; m.slot=f.w;
#endif
    return m;
}
#if HY_BASE || HY_AMBIENT || HY_COMBINED
float hy_pixel_width(float depth){
    return 2*depth/max(1.e-6f,float(HY_SIZE.y)*asfloat(TI_RAW(22u).w));
}
// Measure separation along the receiving plane, not along camera Z.
// Neighbors on a sloping surface can have very different depths.
float hy_receiver_weight(HySurface m,float3 origin,uint2 q,float pixelWidth,float4 kernel){
    float4 g=TI_LOAD(gbuf,q);
    float alignment=dot(m.n,g.xyz);
    if(g.w<=0 || alignment<kernel.y)return 0;
    float3 delta=TI_LOAD(receivers,hy_plane(q,3u)).xyz-origin;
    float height=abs(dot(m.g,delta));
    return saturate((alignment-kernel.y)/(1-kernel.y))
        *saturate(1-height/max(pixelWidth*kernel.z,1e-6f));
}
#endif
float3 hy_diffuse(HySurface m) {
    return m.live*(1-m.metal)*(1-m.transmit)*m.color;
}
float3 hy_fresnel(float3 f0,float cosine) {
    float a=1-saturate(cosine),a2=a*a;
    return lerp(f0,1,a2*a2*a);
}
// Cosine-weighted Cook-Torrance response using correlated Smith masking.
bool hy_trace_specular(HySurface m) {
    return TI_RAW(21u).w!=0u && m.rough<=asfloat(TI_RAW(20u).y) && m.live>0;
}
float3 hy_response(HySurface m,float3 v,float3 l,bool specular=true) {
    float nl=dot(m.n,l);
    float3 diffuse=hy_diffuse(m)/HY_PI;
    if (dot(m.g,l)<0) return diffuse*m.back*saturate(-nl);
    if (m.live<=0 || nl<=0) return 0;
    float nv=max(dot(m.n,v),1e-4f);
    float3 h=hy_unit(v+l,m.n);
    float nh=saturate(dot(m.n,h));
    float a=max(0.002f,m.rough*m.rough);
    float a2=a*a;
    float d=(1-nh*nh)+a2*nh*nh;
    float D=a2/(HY_PI*d*d);
    float V=0.5f/max(nl*sqrt(a2+(1-a2)*nv*nv)+nv*sqrt(a2+(1-a2)*nl*nl),1e-8f);
    float3 F=hy_fresnel(m.f0,dot(h,l));
    return nl*(diffuse*(1-m.back)*(1-F)+(specular?D*V*F:0));
}
// For broad opaque lobes one cosine ray can also estimate reflection.
// hy_cos_weight is the microfacet response divided by cos(theta)/pi.
// A second interface resumes the optical walk with that same direction.
bool hy_joint(HySurface m){
    return TI_RAW(33u).w==0u && TI_RAW(0u).w!=0u && m.rough>=0.55f && m.transmit==0 && any(hy_diffuse(m)>0) &&
        (m.boundary&2u)==0u && hy_trace_specular(m);
}
float3 hy_cos_weight(HySurface m,float3 v,float3 l) {
    float nl=dot(m.n,l);
    if(dot(m.g,l)<=0||nl<=0)return 0;
    float nv=max(dot(m.n,v),1e-4f);
    float3 h=hy_unit(v+l,m.n);
    float nh=saturate(dot(m.n,h));
    float a=m.rough*m.rough;
    float a2=a*a;
    float d=(1-nh*nh)+a2*nh*nh;
    float V=0.5f/max(nl*sqrt(a2+(1-a2)*nv*nv)+nv*sqrt(a2+(1-a2)*nl*nl),1e-8f);
    return (a2*V/(d*d))*hy_fresnel(m.f0,dot(h,l));
}
