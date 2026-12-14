#include <metal_stdlib>
using namespace metal;
struct Params{uint4 size;};
#define READ(at) source_map.read(at)
#define WRITE(value) resolved.write(value,p)
kernel void downsample(constant Params& params [[buffer(0)]],texture2d<float,access::read> source_map [[texture(1)]],texture2d<float,access::write> resolved [[texture(2)]],uint2 p [[thread_position_in_grid]]){
    /* RESOLVE */
}
