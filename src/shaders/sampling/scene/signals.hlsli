// Radiance transport in scene-linear units. A path vertex owns one
// next-event connection and its continuation owns the complementary
// emitter hit. Volume events count against the same depth limit.
struct TiSignals {
#if TI_LAYERS && TI_DISPERSION
    float3 separated[4];
#endif
#if TI_RTXPT
    uint rr_branch;
    float rr_t;
#endif
    float segments;
    float3 proposal;
    float2 motion;
    bool split;
    float3 diffuse, emission, normal, albedo, f0;
    float roughness, distance, specular_distance;
};
