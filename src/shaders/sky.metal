#include <metal_stdlib>
using namespace metal;
#define IMAGE texture2d<float,access::read>
#define OUTPUT texture2d<float,access::write>
#define FETCH(img,p) img.read(uint2(p))
#define MIX mix
#define REVERSE_BITS reverse_bits
/* COMMON */
kernel void sky_radiance(constant Solar& solar [[buffer(0)]],OUTPUT output_map [[texture(2)]],uint2 p [[thread_position_in_grid]]){
    output_map.write(float4(inscatter(solar,sky_direction(p,512)),1),p);
}
kernel void sky_filter(IMAGE input_map [[texture(1)]],OUTPUT output_map [[texture(2)]],uint2 p [[thread_position_in_grid]]){
    output_map.write(convolve_sky(input_map,p),p);
}
kernel void cloud_view(constant CloudView& window_cfg [[buffer(3)]],OUTPUT output_map [[texture(2)]],uint2 p [[thread_position_in_grid]]){
    output_map.write(visible_radiance(window_cfg,p),p);
}
