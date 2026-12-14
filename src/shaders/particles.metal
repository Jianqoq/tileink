#include <metal_stdlib>
using namespace metal;
struct Frame { float4x4 camera; uint4 grid; };
#define EMITTER(i) sources[i]
#define STATE(i,v) states[i]=v
#define SPRITE(i) sprites[i]
#define CLIP(v) (cfg.camera*float4(v,1))
#define MASK(i,v) masks[i]=v
#define BIN(i) bins[i]
#define BIT(v) ctz(v)
#define FETCH(t,p) t.read(p)
#define WRITE(p,v) output_map.write(v,p)
#define MIX mix
/* SHARED */
kernel void simulate(constant Frame& cfg [[buffer(0)]],device const float4* sources [[buffer(1)]],
    device float4* states [[buffer(2)]],uint index [[thread_position_in_grid]]){
/* SIM */
}
kernel void bin_particles(constant Frame& cfg [[buffer(0)]],device const float4* sprites [[buffer(3)]],
    device uint* masks [[buffer(4)]],uint2 tile [[thread_position_in_grid]]){
/* BIN */
}
kernel void draw_particles(constant Frame& cfg [[buffer(0)]],device const float4* sprites [[buffer(3)]],
    device const uint* bins [[buffer(5)]],texture2d<float,access::read> scene_map [[texture(6)]],
    texture2d<float,access::read> depth_map [[texture(7)]],texture2d<float,access::write> output_map [[texture(8)]],
    uint2 pixel [[thread_position_in_grid]]){
/* DRAW */
}
