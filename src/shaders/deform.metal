#include <metal_stdlib>
using namespace metal;
#define PALETTE(i) palette[i]
#define POSE(i) pose[i]
#define BIND(i) bind_map.read(uint2((i)%1024u,(i)/1024u))
#define STORE(at,v) stream_out.write(v,at)
kernel void deform(texture2d<float,access::read> bind_map [[texture(0)]],
 device const float4* pose [[buffer(1)]],texture2d<float,access::write> stream_out [[texture(2)]],
 device const float4* palette [[buffer(3)]], uint2 tid [[thread_position_in_grid]]){
/* KERNEL */
}
