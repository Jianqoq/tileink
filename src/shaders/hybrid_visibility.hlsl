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
struct Vertex {
    float3 position : POSITION;
    float3 normal : NORMAL;
    float2 uv : TEXCOORD0;
};
struct Varying {
    nointerpolation uint base : TEXCOORD0;
    float4 position : SV_Position;
};
Varying vertex_main(Vertex v, uint id : SV_InstanceID) {
    InstanceData draw=instances[batch.first+id];
    Varying o;
    o.base=draw.data.z>0?~0u:(uint(draw.data.x)<<uint(draw.data.y));
    o.position=mul(transpose(float4x4(draw.a,draw.b,draw.c,draw.d)),float4(v.position,1));
    return o;
}
float4 fragment_main(Varying v, uint prim : SV_PrimitiveID) : SV_Target {
    uint key=v.base|prim;
    return float4((key>>uint4(0,8,16,24))&255u)/255.0f;
}
