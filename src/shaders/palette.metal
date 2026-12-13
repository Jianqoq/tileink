#include <metal_stdlib>
using namespace metal;
#define BONE(i) bones[i]
#define JOINT(i,v) palette[i]=v
kernel void compose_joints(device const float4* bones [[buffer(0)]],device float4* palette [[buffer(1)]],uint i [[thread_position_in_grid]]){
/* COMPOSE */
}
