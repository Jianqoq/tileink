#include <metal_stdlib>
using namespace metal;
#define SAMPLE_IMAGE texture2d<float, access::read>
#define READ(image,pixel) image.read(uint2(pixel))
#define TRANSFORM(matrix,vector) ((matrix)*(vector))
#define BLEND mix
#define REVERSE_BITS reverse_bits
uint2 dimensions(SAMPLE_IMAGE image) {
    return uint2(image.get_width(),image.get_height());
}
/* SHADING */

kernel void illuminate(
    constant LightingParams& lighting [[buffer(0)]],
    SAMPLE_IMAGE base_map [[texture(1)]],
    SAMPLE_IMAGE surface_map [[texture(2)]],
    SAMPLE_IMAGE camera_depth [[texture(3)]],
    SAMPLE_IMAGE shadow_depth [[texture(4)]],
    SAMPLE_IMAGE sky_map [[texture(5)]],
    texture2d<float,access::write> radiance [[texture(6)]],
    uint2 p [[thread_position_in_grid]]) {
    if (any(p >= lighting.extent.xy)) return;
    radiance.write(shade(p, lighting, base_map, surface_map, camera_depth, shadow_depth, sky_map),p);
}
kernel void tone_map(
    constant LightingParams& lighting [[buffer(0)]],
    SAMPLE_IMAGE hdr_map [[texture(6)]],
    texture2d<float,access::write> output_map [[texture(7)]],
    uint2 p [[thread_position_in_grid]]) {
    if (any(p >= lighting.extent.xy)) return;
    float4 value = READ(hdr_map,p);
    output_map.write(lighting.extent.w == 0 ? display_color(value, lighting.eye_exposure.w) : value,p);
}
