// Radiance transport in scene-linear units. A path vertex owns one
// next-event connection and its continuation owns the complementary
// emitter hit. Volume events count against the same depth limit.
struct TiSignals {
#if TI_RESTIR_PT
    TiPtState pt;
#endif
#if TI_FILTER_OUTPUT && !TI_LOCAL_RESUME
    float3 screen;
#endif
#if TI_RR_OUTPUT && !TI_LOCAL_RESUME
    float4 optical_target;
#endif
#if TI_COVERAGE
    bool other_surface;
#endif
#if TI_SPATIAL
    float3 gi,reflection,transmission;
    float glass;
    bool transmitted;
#endif
    float segments;
    float3 proposal;
    float2 motion;
    bool split;
    float3 diffuse, emission, normal, albedo, f0;
    float roughness, distance, specular_distance;
};
