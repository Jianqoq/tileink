
// See uniform block in hybrid/uniforms.rs. All transport stays scene-linear.
#define SIZE settings.region.xy
#define FRAME_NO settings.region.w
#define VIEW_ID settings.options.w
#define EYE asfloat(TI_RAW(2))
#define KEY_AXIS asfloat(TI_RAW(3))
// 0: absent, 1: analytic key, 2: primary-only daylight disk.
#define KEY_COLOR asfloat(TI_RAW(4))
#define DAYLIGHT_KEY (KEY_COLOR.w==2.)
#define AA_OFFSETS asfloat(TI_RAW(5))
#define DIRECT_CFG TI_RAW(0)
#define OCC asfloat(TI_RAW(1))
#define OPTICS asfloat(TI_RAW(21))
#define LIMITS TI_RAW(22)
#define STRATIFY_TRANSMISSION ((LIMITS.w&2u)!=0u)
#define FILTERS TI_RAW(39)
#define DIFFUSE_SPATIAL 1u
#define DIFFUSE_REBLUR 3u
#define LAMPS TI_RAW(40)
#define FINAL_SIZE (TI_RAW(42).xy)
static const float PI_H=3.14159265358979323846;
static const float TAU_H=6.2831853071795864769;
static const float INF_H=3.402823466e38f;

float3 sane(float3 c){return all(isfinite(c))?max(c,0):0;}
float3 unit_h(float3 v,float3 def){float len2=dot(v,v);return len2>1e-25?v*rsqrt(len2):def;}
float3 side_h(float3 n){
    return normalize(cross(abs(n.z)>.875?float3(0,1,0):float3(0,0,1),n));
}
float3 around_h(float3 n,float3 local){
    float3 a=side_h(n);
    return local.x*a+local.y*cross(n,a)+local.z*n;
}
float3 along_h(float3 n,float3 v){
    float3 a=side_h(n);
    return float3(dot(v,a),dot(v,cross(n,a)),dot(v,n));
}
float2 azimuth(float turn){
    float s,c;
    sincos(TAU_H*turn,s,c);
    return float2(c,s);
}
// H9. The two powers of 1 / plastic constant, rounded in fixed point.
// Multiplication before conversion keeps the fractional bits at large indices.
float2 r2(uint sequence){
    uint2 words=sequence*uint2(0xc13fa9a9u,0x91e10da6u);
    return (float2(words>>9u)+.5)*exp2(-23.);
}
uint mix_h(uint x){
    x^=x>>16u;x*=0x7feb352du;
    x^=x>>15u;x*=0x846ca68bu;
    return x^(x>>16u);
}
float uniform_h(uint key){return (float(mix_h(key)>>9u)+.5)*exp2(-23.);}
uint pixel_index(uint2 p){return p.x+p.y*SIZE.x;}
uint2 pixel_at(uint index){return uint2(index%SIZE.x,index/SIZE.x);}
uint dimension_seed(uint2 p,uint dimension){
    return mix_h(pixel_index(p)^mix_h(settings.options.x+dimension*0x9e3779b9u));
}
float2 sample_square(uint2 p,uint dimension,uint sample_index){
    uint key=dimension_seed(p,dimension);
    return frac(r2(sample_index+1u)+float2(uniform_h(key),uniform_h(key+1u)));
}
float3 cosine_h(float2 u,float3 n){
    return around_h(n,float3(azimuth(u.y)*sqrt(u.x),sqrt(saturate(1-u.x))));
}
float4 project_h(float4 v,uint row){
    return float4(dot(v,asfloat(TI_RAW(row))),dot(v,asfloat(TI_RAW(row+1))),
                  dot(v,asfloat(TI_RAW(row+2))),dot(v,asfloat(TI_RAW(row+3))));
}
float2 raster_h(float4 clip){
    return (clip.xy/clip.w*float2(.5,-.5)+.5)*float2(SIZE);
}
void optical_ray_h(float2 pixel,uint matrix,out float3 org,out float3 dir,out float far_t){
    float2 ndc=(pixel/float2(SIZE)*2-1)*float2(1,-1);
    float4 a=project_h(float4(ndc,0,1),matrix);
    float4 b=project_h(float4(ndc,1,0),matrix);
    org=a.xyz/a.w;
    float3 span=b.xyz-org*b.w;
    dir=normalize(span);
    far_t=b.w==0?INF_H:length(span)/abs(b.w);
}
float3 camera_dir(uint2 p){
    float2 uv=(float2(p)+.5)/float2(SIZE);
    float2 ndc=(uv*2-1)*float2(1,-1);
    float4 near_point=project_h(float4(ndc,0,1),7u);
    return EYE.w!=0?normalize(near_point.xyz/near_point.w-EYE.xyz):normalize(EYE.xyz);
}
float3 toward_eye(float3 position){
    return EYE.w!=0?normalize(EYE.xyz-position):-normalize(EYE.xyz);
}
float pixel_width(float depth){return asfloat(TI_RAW(6).x)*(TI_RAW(6).y!=0?depth:1);}
float depth_at(float3 position){return abs(dot(asfloat(TI_RAW(20)),float4(position,1)));}
bool inside_view(int2 p){return all(p>=0)&&all(p<int2(SIZE));}
uint2 tile_pos(uint2 p,uint plane){
    if(plane<3u)return p+uint2(SIZE.x*plane,0);
    uint k=p.y+(plane-3u)*SIZE.y;
    return uint2(p.x+SIZE.x*(k%3),SIZE.y+k/3);
}
struct SurfaceH{
    float3 n;
    float depth;
    float3 albedo;
    float rough;
    float3 emit;
    float metal;
    float glass;
    float3 spec;
    float ior;
    float3 back_color;
    float back;
    uint flags;
};
static const uint SURFACE_CURVED=1u;
static const float DIFFUSE_TRANSMISSION_OFFSET=65536.;
static const float ROUGH_REFLECTION_NOT_TRACED=-65504.;
static const float UNFILTERED_SPECTRAL_TRANSMISSION=-2.;
// Transmitted RGB carries camera-visible emission. The PSR slot carries the stochastic remainder.
// More negative tags encode the reflected fraction at the first interior face.
static const float LENS_EMISSION_PARTITION=-3.;
static const uint STRATIFIED_TRANSMISSION_BIT=1u<<23u;
static const uint SURFACE_SHEET=2u;
static const uint SURFACE_FLAT=4u;
static const uint SURFACE_FRONT=8u;
static const uint SURFACE_TRANSPORT=16u;
static const uint SURFACE_OPEN=32u;
static const uint SURFACE_BEAM_RECEIVER=64u;
float4 surface_tag(Texture2D<float4> image,uint2 p){return TI_LOAD(image,tile_pos(p,0));}
SurfaceH load_surface(Texture2D<float4> image,uint2 p){
    float4 a=surface_tag(image,p);
    float4 b=TI_LOAD(image,tile_pos(p,1));
    float4 c=TI_LOAD(image,tile_pos(p,2));
    float4 d=TI_LOAD(image,tile_pos(p,3));
    float4 e=TI_LOAD(image,tile_pos(p,4));
    SurfaceH m;
    m.n=a.xyz;m.depth=a.w;m.albedo=b.rgb;m.rough=b.a;
    m.emit=c.rgb;m.metal=float(uint(c.w)&4095u)/4095.;m.glass=float(uint(c.w)>>12u)/4095.;
    m.spec=d.rgb;m.ior=d.w;m.back_color=e.rgb;
    m.back=float(uint(e.w)&65535u)/65535.;m.flags=uint(e.w)>>16u;
    return m;
}
#if HAVE_HITS
float4 receiver(uint2 p,uint plane){return TI_LOAD(receivers,p+uint2(0,SIZE.y*plane));}
float4 position_h(uint2 p){return receiver(p,3u);}
float3 geom_h(uint2 p){return receiver(p,0u).xyz;}
float2 displacement_h(uint2 p){return receiver(p,2u).xy;}
float2 motion_h(uint2 p){return displacement_h(p)+AA_OFFSETS.xy-AA_OFFSETS.zw;}
#endif
#if HAVE_G
SurfaceH surface_h(uint2 p){return load_surface(gb,p);}
float4 tag_h(uint2 p){return surface_tag(gb,p);}
#endif
float transmitted_h(float ndv,float eta){
    float st=(1-ndv*ndv)*eta*eta;
    if(st>=1)return 1;
    if(eta==1)return 0;
    float ct=sqrt(1-st);
    float2 a=float2(ndv*eta,ndv),b=float2(ct,ct*eta);
    float2 r=(a-b)/max(a+b,1.e-20);
    return .5*dot(r,r);
}
float glass_f(float f,SurfaceH m){
    return (m.flags&SURFACE_SHEET)!=0?2*f/(1+f):f;
}
float3 mirror_tint(SurfaceH m,float nv){
    float f=transmitted_h(saturate(nv),1/max(1,m.ior));
    float3 metal=lerp(m.albedo,1,pow(1-saturate(nv),5));
    float3 dielectric=lerp(f*m.spec,glass_f(f,m),m.glass);
    return lerp(dielectric,metal,m.metal);
}
float3 diffuse_h(SurfaceH m,float3 view){
    float3 scale=(1-m.metal)*(1-m.glass)*m.albedo;
    // The specular weight multiplies the whole Fresnel term, including grazing incidence.
    float f=transmitted_h(saturate(dot(view,m.n)),1/max(1,m.ior));
    return scale*(1-saturate(m.spec*f));
}
float3 glossy_weight(SurfaceH m){
    return max(1.e-4,mirror_tint(m,1));
}
bool optical_lobe(SurfaceH m){
    return LIMITS.w!=0u && m.rough<=OPTICS.y && (m.glass>0||m.metal>0||any(m.spec>0));
}
bool planar_mirror_h(SurfaceH m){
    return m.metal==1&&m.glass==0&&m.rough==0&&(m.flags&SURFACE_CURVED)==0u&&!any(m.emit>0);
}
#if HAVE_SCENE
float3 sky_color_from(TI_IMAGE panorama,float3 d){
    float3 c=0;
    if(LAMPS.w>0){
        float3 v=ti_sky_rotate(d,-settings.sky_rotation.xyz);
        float2 uv=float2(frac(atan2(v.z,v.x)/TAU_H),acos(clamp(v.y,-1,1))/PI_H);
        uint2 dims=settings.sky_extent.xy;
        c=TI_LOAD(panorama,min(uint2(uv*dims),dims-1)).rgb;
    }
#if TI_POINT_PROGRAM
    c=ti_program_sky(d,c);
#endif
    return c;
}
#endif
float3 sky_color(float3 d){
#if HAVE_SCENE
    return sky_color_from(sky,d);
#else
    return 0;
#endif
}
