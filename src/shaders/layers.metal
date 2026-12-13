#include <metal_stdlib>
using namespace metal;
#define MIX mix
/* COMMON */
kernel void accumulate_layer(constant uint4& config [[buffer(0)]],
    texture2d<float,access::read> front_map [[texture(1)]],
    texture2d<float,access::read> back_map [[texture(2)]],
    texture2d<float,access::write> accum_map [[texture(3)]],uint2 p [[thread_position_in_grid]]){
    if(any(p>=config.xy))return;
    float4 back=back_map.read(p);
    accum_map.write(config.z==0?back:layer_over(front_map.read(p),back),p);
}
kernel void finish_layers(constant uint4& config [[buffer(0)]],
    texture2d<float,access::read> front_map [[texture(1)]],
    texture2d<float,access::read> back_map [[texture(2)]],
    texture2d<float,access::write> result_map [[texture(4)]],uint2 p [[thread_position_in_grid]]){
    if(any(p>=config.xy))return;
    float4 rgba=layer_over(front_map.read(p),back_map.read(p));
    result_map.write(layer_display(rgba,config.z!=0,as_type<float>(config.w)),p);
}
