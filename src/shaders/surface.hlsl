#define SAMPLE_IMAGE Texture2D<float4>
#define READ(img,p) img.Load(int3(p,0))
#define TRANSFORM(m,v) mul(m,v)
#define BLEND lerp
#define REVERSE_BITS reversebits
#define DX ddx
#define DY ddy
#define COLUMNS(a,b,c,d) transpose(float4x4(a,b,c,d))
#define REJECT discard
uint2 dimensions(SAMPLE_IMAGE img) {
    uint w,h;
    img.GetDimensions(w,h);
    return uint2(w,h);
}
/* LIGHTING */
struct Draw {float4x4 clip; float4 x,y,z,info;};
#ifdef __spirv__
[[vk::push_constant]]
#endif
ConstantBuffer<Draw> draw : register(b0);
SAMPLE_IMAGE pixels : register(t0);
SAMPLE_IMAGE params : register(t1);
SAMPLE_IMAGE sky_map : register(t2);
SAMPLE_IMAGE shadows : register(t3);
SAMPLE_IMAGE background : register(t4);
SAMPLE_IMAGE camera_z : register(t5);
SAMPLE_IMAGE previous_z : register(t6);
struct Vertex {
    float3 position : POSITION;
    float3 normal : NORMAL;
    float2 uv : TEXCOORD0;
    float4 tangent : TANGENT;
    float4 color : COLOR;
    float2 uv1 : UVONE;
    float4 uv23 : UVPAIR;
};
struct Varying {
    float4 position : SV_Position;
    float3 normal : NORMAL;
    float4 tangent : TANGENT;
    float4 color : COLOR;
    float4 uv01 : TEXCOORD0;
    float4 uv23 : TEXCOORD1;
};
Varying vertex_main(Vertex v) {
    Varying o;
    o.position=mul(draw.clip,float4(v.position,1));
    o.normal=v.normal.x*draw.x.xyz+v.normal.y*draw.y.xyz+v.normal.z*draw.z.xyz;
    float3 t=v.tangent.x*cross(draw.y.xyz,draw.z.xyz)+v.tangent.y*cross(draw.z.xyz,draw.x.xyz)+v.tangent.z*cross(draw.x.xyz,draw.y.xyz);
    o.tangent=float4(t,v.tangent.w)*draw.info.z;
    o.color=v.color;
    o.uv01=float4(v.uv,v.uv1);
    o.uv23=v.uv23;
    return o;
}
/* BRDF */
/* SURFACE */
float4 fragment_main(Varying v, bool front : SV_IsFrontFace) : SV_Target {
    return surface(v,front,draw.info,float3(draw.x.w,draw.y.w,draw.z.w),pixels,params,sky_map,shadows,background,camera_z,previous_z);
}
