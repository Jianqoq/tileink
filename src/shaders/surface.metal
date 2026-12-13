#include <metal_stdlib>
using namespace metal;
#define SAMPLE_IMAGE texture2d<float, access::read>
#define READ(img,p) img.read(uint2(p))
#define TRANSFORM(m,v) ((m)*(v))
#define BLEND mix
#define REVERSE_BITS reverse_bits
#define DX dfdx
#define DY dfdy
#define COLUMNS(a,b,c,d) float4x4(a,b,c,d)
#define REJECT discard_fragment()
uint2 dimensions(SAMPLE_IMAGE img) { return uint2(img.get_width(),img.get_height()); }
/* LIGHTING */
struct Draw {float4x4 clip; float4 x,y,z,info;};
struct Vertex {
    packed_float3 position,normal; float2 uv;
    packed_float4 tangent,color; float2 uv1; packed_float4 uv23;
};
struct Varying {
    float4 position [[position]];
    float4 delta;
    float clip_w;
    float3 normal;
    float4 tangent,color,uv01,uv23;
    float4 data [[flat]];
    float3 factors [[flat]];
};
vertex Varying vertex_main(uint i [[vertex_id]], device const Vertex* vertices [[buffer(0)]],device const Draw* draws [[buffer(1)]], uint instance [[instance_id]], SAMPLE_IMAGE posed [[texture(0)]], SAMPLE_IMAGE before_pose [[texture(1)]]) {
    Draw draw=draws[instance];
    Vertex v=vertices[i];
    float3 offset=float3(0);
    if(abs(draw.info.z)>1.5f){
        uint2 at=uint2(3u*(i%256u),i/256u);
        v.position=posed.read(at).xyz;
        v.normal=posed.read(at+uint2(1,0)).xyz;
        v.tangent=posed.read(at+uint2(2,0));
        if(draw.info.y==7.0f) offset=before_pose.read(at).xyz-float3(v.position);
        draw.info.z*=0.5f;
    }
    float3 t=v.tangent.x*cross(draw.y.xyz,draw.z.xyz)+v.tangent.y*cross(draw.z.xyz,draw.x.xyz)+v.tangent.z*cross(draw.x.xyz,draw.y.xyz);
    float4 projected=draw.clip*float4(v.position,1);
    return {projected,draw.clip*float4(offset,0),projected.w,float3x3(draw.x.xyz,draw.y.xyz,draw.z.xyz)*float3(v.normal),
        float4(t,v.tangent.w)*draw.info.z,float4(v.color),float4(v.uv,v.uv1),float4(v.uv23),draw.info,float3(draw.x.w,draw.y.w,draw.z.w)};
}
/* BRDF */
/* BLOCKS */
#ifdef HAS_BLOCKS
#define PAGES array<SAMPLE_IMAGE,7> pages,
#define WITH_PAGES pages,
#define PAGE(i) pages[i]
#define EXTRA_INPUTS ,array<SAMPLE_IMAGE,7> pages [[texture(9)]]
#else
#define EXTRA_INPUTS
#define PAGES
#define WITH_PAGES
#endif
/* SURFACE */
fragment float4 fragment_main(Varying v [[stage_in]], bool front [[front_facing]],
    SAMPLE_IMAGE pixels [[texture(0)]], SAMPLE_IMAGE params [[texture(1)]], SAMPLE_IMAGE sky_map [[texture(2)]],
    SAMPLE_IMAGE shadows [[texture(3)]], SAMPLE_IMAGE background [[texture(4)]],
    SAMPLE_IMAGE camera_z [[texture(5)]], SAMPLE_IMAGE previous_z [[texture(6)]] EXTRA_INPUTS) {
    return surface(WITH_PAGES v,front,v.data,v.factors,pixels,params,sky_map,shadows,background,camera_z,previous_z);
}
