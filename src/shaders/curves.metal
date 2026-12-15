#include <metal_stdlib>
using namespace metal;
struct Params{packed_uint3 extent;float width;};
#define DATA(i) segments[i]
#define TILE(i) tiles[i]
#define DEPTH_SIZE(v) v=uint2(depth_map.get_width(),depth_map.get_height())
#define READ_Z(at) depth_map.read(at)
#define READ(t) t.read(p)
#define WRITE(v) out_map.write(v,p)
#define MIX mix
kernel void draw_curves(constant Params& params [[buffer(0)]],device const float4* segments [[buffer(1)]],device const uint* tiles [[buffer(2)]],texture2d<float,access::read> scene_map [[texture(3)]],texture2d<float,access::read> depth_map [[texture(4)]],texture2d<float,access::write> out_map [[texture(5)]],uint2 p [[thread_position_in_grid]]){
/* DRAW */
}
