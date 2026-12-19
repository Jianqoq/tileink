// Compact visibility G-buffer. Preserve the physical TLAS slot even if
// multiple instances share a mesh or their logical order has changed.
struct InstanceData { float4 a,b,c,d,x,y,z,data; };
#ifdef __spirv__
[[vk::binding(7,0)]]
#endif
cbuffer Instances : register(b0) { InstanceData instances[128]; };
struct Range { uint first; };
#ifdef __spirv__
[[vk::push_constant]]
#endif
ConstantBuffer<Range> batch : register(b1);
#ifdef TI_CUTOUT
Texture2D<float4> alpha_page : register(t0);
#define TI_ALPHA_PAGE(tex) alpha_page
/* ALPHA SAMPLING */
#endif
#ifdef __spirv__
#define TI_LOCATION(n) [[vk::location(n)]]
#else
#define TI_LOCATION(n)
#endif
struct Vertex {
    TI_LOCATION(0) float3 position : POSITION;
#ifdef TI_CUTOUT
    TI_LOCATION(2) float2 uv : TEXCOORD0;
#ifdef TI_EXTENDED
    TI_LOCATION(4) float4 color : COLOR;
    TI_LOCATION(5) float2 uv1 : UVONE;
    TI_LOCATION(6) float4 uv23 : UVPAIR;
#endif
#endif
};
struct Varying {
    nointerpolation uint base : TEXCOORD0;
#ifdef TI_CUTOUT
    nointerpolation uint4 rect : TEXCOORD1;
    nointerpolation float4 tr : TEXCOORD2;
    nointerpolation float4 scale : TEXCOORD3;
    nointerpolation float2 mask : TEXCOORD4;
    float3 attr : TEXCOORD5;
#endif
    float4 position : SV_Position;
};
Varying vertex_main(Vertex v, uint id : SV_InstanceID) {
    InstanceData draw=instances[batch.first+id];
    Varying o;
#ifdef TI_CUTOUT
    o.base=asuint(draw.data.x);
    o.rect=uint4(draw.x);
    o.tr=draw.y;
    o.scale=float4(draw.z.xy,draw.data.w,draw.z.w);
    o.mask=draw.data.yz;
    uint set_id=uint(draw.z.z);
#ifdef TI_EXTENDED
    float2 uv=set_id==0u?v.uv:set_id==1u?v.uv1:set_id==2u?v.uv23.xy:v.uv23.zw;
    o.attr=float3(uv,v.color.a);
#else
    o.attr=float3(set_id==0u?v.uv:0,1);
#endif
#else
    o.base=draw.data.z>0?~0u:(uint(draw.data.x)<<uint(draw.data.y));
#endif
    o.position=mul(transpose(float4x4(draw.a,draw.b,draw.c,draw.d)),float4(v.position,1));
    return o;
}
float4 fragment_main(Varying v, uint prim : SV_PrimitiveID) : SV_Target {
#ifdef TI_CUTOUT
    if(v.mask.y>0){
        float alpha=v.mask.x*v.attr.z;
        if(v.rect.z!=0u){
            uint b=uint(v.scale.z);
            uint4 blocks=uint4(b&15u,(b>>4u)&15u,b>>8u,0);
            alpha*=ti_sample_alpha(0,v.rect,v.tr,v.scale,blocks,v.attr.xy);
        }
        if(alpha<v.mask.y)discard;
    }
#endif
    uint key=v.base|prim;
    return float4((key>>uint4(0,8,16,24))&255u)/255.0f;
}
