// Raw rows 0..24 are renderer constants. Rows 25..33 follow the point
// program ABI, so authored programs see exactly the same data as Path.
#define HY_SIZE settings.region.xy
#define HY_FRAME settings.region.w
#if HY_NRC_CHECKERBOARD
// NRD 4.18 (D1). Each packed X represents two adjacent receivers.
uint2 hy_nrc_checker_pixel(uint2 packed) {
    return uint2(packed.x*2u+((packed.y+HY_FRAME)&1u),packed.y);
}
#endif
#define HY_CAMERA asfloat(TI_RAW(2u)).xyz
#define HY_HISTORY ((TI_RAW(0u).x & 1u) != 0u)
#define HY_RESERVOIR_HISTORY ((TI_RAW(0u).x & 2u) != 0u)
#define HY_FILTER_DIFFUSE (TI_RAW(23u).w != 0u)
#define HY_SUN asfloat(TI_RAW(3u))
#define HY_RADIANCE asfloat(TI_RAW(4u)).xyz
#define HY_INF 3.402823466e38f
#define HY_PI 3.141592653589793f
// FilterSettings::rows. The point table follows these fixed-size rows.
#define HY_DIRECT_KERNEL asfloat(TI_RAW(35u))
#define HY_AO_KERNEL asfloat(TI_RAW(36u))
#define HY_AO_HALF int(HY_AO_KERNEL.x)
#define HY_SPEC_KERNEL asfloat(TI_RAW(37u))
#define HY_NRD_RANGE asfloat(TI_RAW(39u).x)
#define HY_HIT_SCALE asfloat(TI_RAW(39u).yzw)

// Both radiance signals use the NRD 4.18 REBLUR color representation (D1).
float3 hy_unpack_reblur(float3 signal) {
    float rb=signal.x-signal.z;
    return float3(rb+signal.y,signal.x+signal.z,rb-signal.y);
}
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
    float3 backTint;
    float row;
    float live;
    float slot;
    uint boundary; // front face, volume, open interface
};
uint hy_rgb8(float3 value) {
    uint3 q=uint3(saturate(value)*255+.5f);
    return q.x|(q.y<<8u)|(q.z<<16u);
}
float3 hy_unpack_rgb(float packed) {
    return float3((uint(packed).xxx>>uint3(0,8,16))&255u)*(1.f/255.f);
}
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
#if HY_RESOLVE || HY_RECONSTRUCTED || HY_PREPARE || HY_LOCAL_PREPARE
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
    m.emission=c.rgb; m.back=0; m.backTint=1;
#else
    float4 d=TI_LOAD(image,hy_tile(p,3));
    m.rough=b.x; m.metal=b.y; m.transmit=b.z;
    m.color=c.rgb; m.back=c.w;
    m.f0=d.rgb; m.eta=d.w;
    float4 e=TI_LOAD(image,hy_tile(p,4));
    m.emission=e.rgb; m.backTint=hy_unpack_rgb(e.w);
#endif
#else
    float4 d=TI_LOAD(image,hy_tile(p,3));
    float4 e=TI_LOAD(image,hy_tile(p,4));
    float4 f=TI_LOAD(image,hy_tile(p,5));
    m.color=b.xyz; m.metal=b.w;
    m.f0=c.xyz; m.rough=c.w;
    m.emission=d.xyz; m.transmit=d.w;
    m.g=e.xyz; m.eta=e.w;
    uint flags=asuint(f.z);
    m.back=f.x; m.row=f.y; m.live=float(flags&1u); m.boundary=(flags>>1u)&7u; m.slot=f.w;
    m.backTint=hy_unpack_rgb(float((flags>>4u)&0xffffffu));
#endif
    return m;
}
#if HY_BASE || HY_AMBIENT || HY_COMBINED || HY_COMPOSE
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
// The diffuse base already has the metal fraction removed. Only the
// dielectric fraction competes with that base for the remaining energy.
float3 hy_dielectric_f0(HySurface m) {
    return saturate((m.f0-m.metal*m.color)/max(1.e-6f,1-m.metal));
}
float3 hy_matte_weight(HySurface m,float nv) {
    float angle=lerp(saturate(nv),1,m.rough*m.rough);
    return (1-m.back)*(1-hy_fresnel(hy_dielectric_f0(m),angle));
}
// Recover the dielectric tint from the stored normal-incidence color.
// The conductor and dielectric fractions have different grazing responses.
// Evaluate the same interface used by the optical rays, including when
// scoring a candidate for direct lighting.
float3 hy_dielectric(HySurface m,float cosine) {
    float ci=saturate(cosine),ct;
    float f=ti_glass_fresnel(ci,rcp(m.eta),ct);
    float r=(m.eta-1)/(m.eta+1);
    float3 tint=saturate((m.f0-m.metal*m.color)/max(1.e-12f,r*r));
    return tint*f;
}
// Transmission replaces only the dielectric part. hy_dielectric already
// contains its area fraction. Mixing the entire F0 with the glass response
// would attenuate the conductor again at a filtered material boundary.
float3 hy_interface(HySurface m,float cosine,float glass,float reflectance) {
    float3 dielectric=lerp(hy_dielectric(m,cosine),(1-m.metal)*reflectance,glass);
    return dielectric+m.metal*hy_fresnel(m.color,cosine);
}
float3 hy_interface(HySurface m,float cosine) {
    return hy_interface(m,cosine,0,0);
}
bool hy_delta(HySurface m) {
    return m.rough<0.001f;
}
bool hy_trace_specular(HySurface m) {
    return TI_RAW(21u).w!=0u && m.rough<=asfloat(TI_RAW(20u).y) && m.live>0;
}
bool hy_narrow_specular(HySurface m) {
    return m.rough*m.rough<0.08f;
}
#ifdef HY_DIRECT_SPECULAR_PLANE
bool hy_filter_direct_specular(HySurface m) {
    return m.live>0 && m.depth<HY_NRD_RANGE && m.transmit==0 && !hy_trace_specular(m);
}
#endif
// Sharp samples may still reference an irradiance record. Transmitting
// samples may contain combined reflection and transmission. Only ordinary
// glossy samples are complete, compatible inputs to the spatial filter.
// Check this when budgeting rays too, so a rejected donor cannot leave a hole.
bool hy_spatial_donor(HySurface m) {
    return m.rough>=0.08f && m.transmit==0 && hy_trace_specular(m);
}
// Split the unit-albedo diffuse and actual glossy responses. Reusing a
// light sample cannot change the Fresnel term of a partially metallic hit.
float3 hy_lobes(HySurface m,float3 v,float3 l,bool specular,out float3 unitLight) {
    float nl=dot(m.n,l);
    unitLight=0;
    if(m.live<=0)return 0;
    if(dot(m.g,l)<0) {
        // The same relative transmission tint as the path BSDF (D80).
        unitLight=m.backTint*m.back*saturate(-nl)/HY_PI;
        return 0;
    }
    if(nl<=0)return 0;
    float nv=max(dot(m.n,v),1e-4f);
    float3 h=hy_unit(v+l,m.n);
    float nh=saturate(dot(m.n,h));
    float a=max(0.002f,m.rough*m.rough);
    float a2=a*a;
    float d=(1-nh*nh)+a2*nh*nh;
    float D=a2/(HY_PI*d*d);
    float V=0.5f/max(nl*sqrt(a2+(1-a2)*nv*nv)+nv*sqrt(a2+(1-a2)*nl*nl),1e-8f);
    float vh=dot(h,l);
    float3 die=hy_dielectric(m,vh);
    float3 F=die+m.metal*hy_fresnel(m.color,vh);
    float3 dielectric=saturate(die/max(1.e-6f,1-m.metal));
    unitLight=(nl*(1-m.back)/HY_PI)*(1-dielectric);
    return specular?(nl*D*V)*F:0;
}
float3 hy_response(HySurface m,float3 v,float3 l,bool specular=true) {
    float3 unitLight;
    float3 glossy=hy_lobes(m,v,l,specular,unitLight);
    return glossy+hy_diffuse(m)*unitLight;
}
// A sharp primary always has its own ray and an initialized optical
// record. Diagnostics, unfiltered outputs and sparse rays never read it.
// D95. Layers count the material entered. This separate bound
// counts actual changes of direction in the camera's optical walk.
#define HY_SCREEN_STEPS (TI_RAW(20u).x&65535u)
#define HY_CAMERA_LIMIT (TI_RAW(20u).x>>16u)
#define HY_OPTICAL_BOUNCES (HY_CAMERA_LIMIT==0u ? 1u+3u*TI_RAW(20u).w : min(HY_CAMERA_LIMIT,1u+3u*TI_RAW(20u).w))
#define HY_REUSE_SLOTS TI_RAW(24u).w
#define HY_IR_BASE (16u+8u*HY_SIZE.x*HY_SIZE.y)
#define HY_IR_STRIDE 80u
bool hy_receiver_guides(HySurface m) {
    return HY_REUSE_SLOTS>0u && m.depth>0 && m.depth<HY_NRD_RANGE &&
           m.rough<0.08f && m.live>0;
}

bool hy_reuse_receiver(HySurface m) {
    return hy_receiver_guides(m) && hy_trace_specular(m);
}

bool hy_mirror_demodulation(HySurface m) {
    return m.metal==1.f && m.transmit==0 && m.rough<0.001f && hy_reuse_receiver(m);
}

bool hy_rear_candidate(HySurface m) {
    if(TI_RAW(40u).w==0u || TI_RAW(21u).w==0u || !hy_receiver_guides(m))return false;
    // Keep the primary specular signal and replace only transmission.
    if((TI_RAW(23u).z&2u)!=0u)return TI_RAW(20u).w>0 && m.transmit==1 && m.metal==0;
    if(hy_mirror_demodulation(m))return !any(m.emission>0);
    return TI_RAW(20u).w>0 && m.transmit==1 && m.metal==0 &&
           ((TI_RAW(23u).z&4u)!=0u || (m.boundary&4u)==0u);
}

// The combined optical record has two float channels per lobe. Positive
// addresses resolve irradiance. A straight sheet can instead carry the
// response of the surface behind it, or its directly visible emission.
// Store exact integers, never float bit patterns that could encode NaNs.
#define HY_RESPONSE_TAG (-8388608.f)
// Both types of optical record use exact integers in FP32. The geometry
// of the primary surface distinguishes opaque mirrors from glass sheets.
#define HY_MIRROR_UNKEYED (-16777216.f)
float2 hy_planar(float3 n) {
    float2 p=n.xy/dot(abs(n),1.0f.xxx);
    return 0.5f+0.5f*float2(p.x+p.y,p.y-p.x);
}
float hy_mirror_key(uint object,float3 normal) {
    if(object>=32767u)return HY_MIRROR_UNKEYED;
    uint2 uv=uint2(saturate(hy_planar(normal))*15+.5f);
    uint key=(object<<9u)|uv.x|(uv.y<<4u)|(uint(normal.z<0)<<8u);
    return -1.f-float(key);
}
float hy_pack_response(float3 response) {
    return float(hy_rgb8(max(response,0.025f)));
}
float3 hy_unpack_weight(float2 link) {
    return hy_unpack_rgb(link.y)*exp2(float(uint(abs(link.x))>>17u)-64.f);
}

// Reconstruct the mixture only where both signals are filtered. Delta
// and near-delta highlights always have a dedicated optical ray.
bool hy_joint_filtered(HySurface m) {
    return TI_RAW(23u).y==2u && TI_RAW(23u).w==2u && m.depth<HY_NRD_RANGE;
}
bool hy_joint(HySurface m){
    bool filtered=hy_joint_filtered(m);
    return TI_RAW(33u).w==0u && TI_RAW(0u).w!=0u && m.rough>=(filtered?0.08f:0.55f) && m.transmit==0 && any(hy_diffuse(m)>0) &&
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
    return (a2*V/(d*d))*hy_interface(m,dot(h,l));
}
