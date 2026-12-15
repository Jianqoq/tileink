#include <metal_stdlib>
using namespace metal;
struct Grid{float4 lo;float4 hi;float4 info;float4 gain;};
#define DATA(b,i) b[i]
#define BITS(x) as_type<uint>(x)
#define FETCH(m,x,y) m.read(uint2(x,y))
#define STORE(p,c) results.write(c,p)
#define SAVE_DIRECT(i,v) direct_hits[i]=v
#define LOAD_DIRECT(i) direct_hits[i]
#define SCENE_ARGS constant Grid& cfg,device const float4* objects,device const float4* nodes,device const float4* faces,
#define SCENE_PASS cfg,objects,nodes,faces,
#define GRID_ARGS constant Grid& cfg,texture2d<float,access::read> history,
#define GRID_PASS cfg,history,
/* TRACE */
kernel void trace_probes(device float4* direct_hits [[buffer(7)]],constant Grid& cfg [[buffer(0)]],device const float4* objects [[buffer(1)]],device const float4* nodes [[buffer(2)]],device const float4* faces [[buffer(3)]],texture2d<float,access::read> history [[texture(4)]],texture2d<float,access::write> results [[texture(5)]],uint2 p [[thread_position_in_grid]]){
/* RAYS */
}
kernel void integrate_probes(texture2d<float,access::read> incident [[texture(6)]],texture2d<float,access::write> results [[texture(5)]],uint2 p [[thread_position_in_grid]]){
/* INTEGRATE */
}
