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
Texture2D<float4> posed : register(t1);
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
    float3 attr : TEXCOORD1;
#endif
    float4 position : SV_Position;
};
Varying vertex_main(Vertex v, uint id : SV_InstanceID, uint vertex : SV_VertexID) {
    InstanceData draw=instances[batch.first+id];
    Varying o;
#ifdef TI_CUTOUT
    // Share the 16 KiB instance window with the pixel stage instead of
    // exporting fourteen extra scalars on every foliage vertex.
    o.base=batch.first+id;
#ifdef TI_SEQUENTIAL
    // Flat attributes come from the first vertex of each triangle list
    // primitive. Its index is either the ordinal or three times that.
    uint primitive=(uint(draw.z.z)&16u)!=0u?vertex:vertex/3u;
    o.base|=primitive<<7u;
#endif
    // The four UV sets use two bits. The pose supplies position only,
    // leaving UVs and vertex opacity in the original indexed geometry.
    uint set_id=uint(draw.z.z)&3u;
    uint pose=uint(draw.z.z)&12u;
    if(pose!=0u)v.position=posed.Load(int3((pose==8u?2u:3u)*(vertex%256u),vertex/256u,0)).xyz;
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
#ifdef TI_SEQUENTIAL
float4 fragment_main(Varying v) : SV_Target {
    uint prim=v.base>>7u;
    v.base&=127u;
#else
float4 fragment_main(Varying v, uint prim : SV_PrimitiveID) : SV_Target {
#endif
#ifdef TI_CUTOUT
    InstanceData draw=instances[v.base];
    if(draw.data.z>0){
        float alpha=draw.data.y*v.attr.z;
        if(draw.data.w==-2.0f){
            alpha*=ti_packed_alpha(uint4(draw.x),v.attr.xy);
        }else if(draw.data.w<0){
            alpha*=ti_repeat_alpha(uint4(draw.x),v.attr.xy);
        }else if(draw.x.z!=0){
            uint b=uint(draw.data.w);
            uint4 blocks=uint4(b&15u,(b>>4u)&15u,b>>8u,0);
            float4 scale=float4(draw.z.xy,draw.data.w,draw.z.w);
            alpha*=ti_sample_alpha(0,uint4(draw.x),draw.y,scale,blocks,v.attr.xy);
        }
        if(alpha<draw.data.z)discard;
    }
    uint key=asuint(draw.data.x)|prim;
#else
    uint key=v.base|prim;
#endif
    return float4((key>>uint4(0,8,16,24))&255u)/255.0f;
}
