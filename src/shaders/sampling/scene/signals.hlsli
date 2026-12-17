// Radiance transport in scene-linear units. A path vertex owns one
// next-event connection and its continuation owns the complementary
// emitter hit. Volume events count against the same depth limit.
struct TiSignals {
    float segments;
    float4 training;
    float3 proposal;
    float2 motion;
    bool split;
    float3 diffuse, emission, normal, albedo, f0;
    float roughness, distance, specular_distance;
};
