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

// The 128 records fit the minimum Vulkan uniform range.
struct InstanceData { float4 a,b,c,d,x,y,z,data; };
#ifdef __spirv__
[[vk::binding(13,0)]]
#endif
cbuffer Instances : register(b0) { InstanceData instances[128]; };
struct Range { uint first; };
#ifdef __spirv__
[[vk::push_constant]]
#endif
ConstantBuffer<Range> batch : register(b1);
SAMPLE_IMAGE pixels : register(t0);
SAMPLE_IMAGE params : register(t1);
SAMPLE_IMAGE camera_z : register(t2);
SAMPLE_IMAGE previous_z : register(t3);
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
#ifdef VISIBILITY_RESOLVE
    nointerpolation float4 ma:TEXCOORD6;
    nointerpolation float4 mb:TEXCOORD7;
    nointerpolation float4 mc:TEXCOORD8;
    nointerpolation float4 md:TEXCOORD9;
#endif
    nointerpolation float4 data : TEXCOORD2;
    nointerpolation float3 factors : TEXCOORD3;
    float4 position : SV_Position;
    float4 delta : TEXCOORD4;
    float clip_w : TEXCOORD5;
    float3 normal : NORMAL;
    float4 tangent : TANGENT;
    float4 color : COLOR;
    float4 uv01 : TEXCOORD0;
    float4 uv23 : TEXCOORD1;
};
SAMPLE_IMAGE posed : register(t4);
SAMPLE_IMAGE before_pose : register(t5);
Varying vertex_main(Vertex v, uint id : SV_InstanceID, uint index:SV_VertexID) {
    InstanceData draw=instances[batch.first+id];
    Varying o=(Varying)0;
#ifdef VISIBILITY_RESOLVE
    if(abs(draw.data.z)>=3){
        o.position=float4(index==1?3:-1,index==2?3:-1,0,1);
        o.data=draw.data;
        o.factors=float3(draw.x.w,draw.y.w,draw.z.w);
        o.normal=draw.x.xyz;o.tangent.xyz=draw.y.xyz;o.color.xyz=draw.z.xyz;
        o.ma=draw.a;o.mb=draw.b;o.mc=draw.c;o.md=draw.d;
        return o;
    }
#endif
    float3 offset=float3(0,0,0);
    if(abs(draw.data.z)>1.5f){
        uint pitch=dimensions(posed).x/256u;
        uint2 at = uint2(pitch*(index%256u),index/256u);
        v.position=READ(posed,at).xyz;
        v.normal=READ(posed,at+uint2(1,0)).xyz;
        v.tangent=float4(0,0,0,0);
        if(pitch==3u)v.tangent=READ(posed,at+uint2(2,0));
        if(draw.data.y==7.0f)offset=READ(before_pose,uint2((dimensions(before_pose).x/256u)*(index%256u),at.y)).xyz-v.position;
        draw.data.z*=0.5f;
    }
    o.delta=mul(transpose(float4x4(draw.a,draw.b,draw.c,draw.d)),float4(offset,0));
    o.data=draw.data;
    o.factors=float3(draw.x.w,draw.y.w,draw.z.w);
    o.position=mul(transpose(float4x4(draw.a,draw.b,draw.c,draw.d)),float4(v.position,1));
    o.clip_w=o.position.w;
    o.normal=v.normal.x*draw.x.xyz+v.normal.y*draw.y.xyz+v.normal.z*draw.z.xyz;
    float3 t=v.tangent.x*cross(draw.y.xyz,draw.z.xyz)+v.tangent.y*cross(draw.z.xyz,draw.x.xyz)+v.tangent.z*cross(draw.x.xyz,draw.y.xyz);
    o.tangent=float4(t,v.tangent.w)*draw.data.z;
    o.color=v.color;
    o.uv01=float4(v.uv,v.uv1);
    o.uv23=v.uv23;
    return o;
}

SAMPLE_IMAGE page0 : register(t6);
SAMPLE_IMAGE page1 : register(t7);
SAMPLE_IMAGE page2 : register(t8);
SAMPLE_IMAGE page3 : register(t9);
SAMPLE_IMAGE page4 : register(t10);
SAMPLE_IMAGE page5 : register(t11);
SAMPLE_IMAGE page6 : register(t12);
#define PAGES
#define WITH_PAGES
#define PAGE(i) page##i
#ifdef VISIBILITY_RESOLVE
/* STREAM MATH */
/* STREAM RESOLVE */
#define OUTPUT_DEPTH ,out float resolved_depth:SV_Depth
#define RESOLVE_DEPTH resolve_visibility(v,front,resolved_depth);
#else
#define OUTPUT_DEPTH
#define RESOLVE_DEPTH
#endif
/* SURFACE */
float4 fragment_main(Varying v, bool front : SV_IsFrontFace OUTPUT_DEPTH) : SV_Target {
    RESOLVE_DEPTH
    return surface(v,front,v.data,v.factors,pixels,params,camera_z,previous_z);
}
