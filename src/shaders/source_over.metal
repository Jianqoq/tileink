#include <metal_stdlib>
using namespace metal;
kernel void source_over(texture2d<float,access::read> base [[texture(0)]],
    texture2d<float,access::read> ui [[texture(1)]],
    texture2d<float,access::write> result [[texture(2)]],
    uint2 p [[thread_position_in_grid]]) {
    if (p.x>=base.get_width() || p.y>=base.get_height()) return;
    float4 front=ui.read(p);
    // Match explicit RGBA8 rounding on the other backends.
    float4 over=front+base.read(p)*(1-front.a);
    result.write(round(over*255.0f)/255.0f,p);
}
