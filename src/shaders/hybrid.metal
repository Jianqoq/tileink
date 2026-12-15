#include <metal_stdlib>
#ifdef INLINE_RAYS
#include <metal_raytracing>
#define RAY_INDEX raytracing::instance_acceleration_structure
#else
#define RAY_INDEX device const float4*
#endif
using namespace metal;
struct FrameRays{float4 lo;float4 size;float4 sun;float4 power;float4 cx;float4 cy;float4 cz;float4 cw;float4 px;float4 py;float4 pz;float4 pw;float4 sea;float4 counts;float4 volume;float4 lamps[16];};
#define IMAGE texture2d<float,access::read>
#define OUT texture2d<float,access::write>
#define DATA(b,i) b[i]
#define BITS(x) as_type<uint>(x)
#define READ(m,p) m.read(uint2(p))
#define WRITE(m,p,c) m.write(c,uint2(p))
#define SCENE_ARGS constant FrameRays& cfg,device const float4* objects,RAY_INDEX nodes,device const float4* faces,
#define SCENE_PASS cfg,objects,nodes,faces,
#define MIX mix
/* RAY LIB */
kernel void secondary(constant FrameRays& cfg [[buffer(0)]],device const float4* objects [[buffer(1)]],
    RAY_INDEX nodes [[buffer(2)]],device const float4* faces [[buffer(3)]],
    IMAGE depth [[texture(4)]],IMAGE normals [[texture(5)]],
    OUT velocities [[texture(6)]],
    OUT directions [[texture(7)]],
    OUT view_depth [[texture(8)]],
    OUT penumbra [[texture(9)]],
    OUT diffuse_light [[texture(10)]],
    OUT specular_light [[texture(11)]],
#ifdef TRACED_WATER
    IMAGE waves [[texture(12)]],
#endif
    uint2 id [[thread_position_in_grid]]){
    /* TRACE */
}
