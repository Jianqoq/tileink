#include <metal_stdlib>
#ifdef INLINE_RAYS
#include <metal_raytracing>
#define RAY_INDEX raytracing::instance_acceleration_structure
#else
#define RAY_INDEX device const float4*
#endif
using namespace metal;
/* CONFIG */
#define DATA(b,i) b[i]
#define BITS(x) as_type<uint>(x)
#define FETCH(m,p) m.read(uint2(p))
#define MIX mix
#define IMAGE texture2d<float,access::read>
#define STORE(p,c) results.write(c,p)
#define SCENE_ARGS constant CameraPath& cfg,device const float4* objects,RAY_INDEX nodes,device const float4* faces,device const float4* attrs,IMAGE atlas,IMAGE environment_map,IMAGE wave_map,
#define SCENE_PASS cfg,objects,nodes,faces,attrs,atlas,environment_map,wave_map,
/* TRANSPORT */
kernel void camera_paths(constant CameraPath& cfg [[buffer(0)]],device const float4* objects [[buffer(1)]],
    RAY_INDEX nodes [[buffer(2)]],device const float4* faces [[buffer(3)]],
    texture2d<float,access::read> history [[texture(4)]],texture2d<float,access::write> results [[texture(5)]],
    device const float4* attrs [[buffer(6)]],texture2d<float,access::read> atlas [[texture(7)]],
    IMAGE environment_map [[texture(8)]],IMAGE wave_map [[texture(9)]],
    uint2 p [[thread_position_in_grid]]){
    /* CAMERA */
}
