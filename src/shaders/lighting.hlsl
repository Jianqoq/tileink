#define SAMPLE_IMAGE Texture2D<float4>
#define READ(image,pixel) image.Load(int3(pixel,0))
#define TRANSFORM(matrix,vector) mul(matrix,vector)
#define BLEND lerp
#define REVERSE_BITS reversebits
uint2 dimensions(SAMPLE_IMAGE image) {
    uint w,h;
    image.GetDimensions(w,h);
    return uint2(w,h);
}
/* SHADING */

ConstantBuffer<LightingParams> lighting : register(b0);
SAMPLE_IMAGE base_map : register(t1);
SAMPLE_IMAGE surface_map : register(t2);
SAMPLE_IMAGE camera_depth : register(t3);
SAMPLE_IMAGE shadow_depth : register(t4);
SAMPLE_IMAGE sky_map : register(t5);
#ifdef __spirv__
[[vk::image_format("rgba16f")]]
#endif
RWTexture2D<float4> radiance : register(u6);
SAMPLE_IMAGE hdr_map : register(t6);
#ifdef __spirv__
[[vk::image_format("rgba8")]]
#endif
RWTexture2D<float4> output_map : register(u7);

[numthreads(8,8,1)]
void illuminate(uint2 p : SV_DispatchThreadID) {
    if (any(p >= lighting.extent.xy)) return;
    radiance[p] = shade(p, lighting, base_map, surface_map, camera_depth, shadow_depth, sky_map);
}
[numthreads(8,8,1)]
void tone_map(uint2 p : SV_DispatchThreadID) {
    if (any(p >= lighting.extent.xy)) return;
    float4 value = READ(hdr_map,p);
    output_map[p] = lighting.extent.w == 0 ? display_color(value, lighting.eye_exposure.w) : value;
}
