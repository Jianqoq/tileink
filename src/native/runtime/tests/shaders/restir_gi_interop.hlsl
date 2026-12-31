#define TILEINK_EXTERNAL_RTXDI_GI 1
#include "Rtxdi/GI/ReSTIRGIParameters.h"
#include "Rtxdi/Utils/RandomSamplerState.hlsli"

RWStructuredBuffer<RTXDI_PackedGIReservoir> gi_records : register(u4);
#define RTXDI_GI_RESERVOIR_BUFFER gi_records
static const float2 neighbor_offsets[1] = { float2(0, 0) };
#define RTXDI_NEIGHBOR_OFFSETS_BUFFER neighbor_offsets

// Identical diffuse receivers and a fixed sample isolate the external API,
// its packed record layout, and the write-to-read dependency.
struct RAB_Surface { float depth; };
RAB_Surface RAB_EmptySurface() { return (RAB_Surface)0; }
RAB_Surface RAB_GetGBufferSurface(int2 pixel, bool previous) {
    RAB_Surface surface;
    surface.depth = all(pixel == 0) ? 1.0f : 0.0f;
    return surface;
}
float RAB_GetSurfaceLinearDepth(RAB_Surface surface) { return surface.depth; }
float3 RAB_GetSurfaceWorldPos(RAB_Surface surface) { return 0; }
float3 RAB_GetSurfaceNormal(RAB_Surface surface) { return float3(0, 0, 1); }
bool RAB_IsSurfaceValid(RAB_Surface surface) { return surface.depth > 0; }
uint RAB_GetMaterial(RAB_Surface surface) { return uint(RAB_IsSurfaceValid(surface)); }
bool RAB_AreMaterialsSimilar(uint a, uint b) { return a == b; }
int2 RAB_ClampSamplePositionIntoView(int2 pixel, bool previous) { return 0; }
float RAB_GetGISampleTargetPdfForSurface(float3 position, float3 radiance, RAB_Surface surface) {
    return RAB_IsSurfaceValid(surface) && position.z > 0 && any(radiance > 0) ? 1.0f : 0.0f;
}
bool RAB_ValidateGISampleWithJacobian(inout float jacobian) {
    return jacobian > 0 && isfinite(jacobian);
}
bool RAB_GetConservativeVisibility(RAB_Surface surface, float3 position) {
    return RAB_IsSurfaceValid(surface) && position.z > 0;
}
bool RAB_GetTemporalConservativeVisibility(RAB_Surface current, RAB_Surface previous, float3 position) {
    return RAB_GetConservativeVisibility(current, position) && RAB_GetConservativeVisibility(previous, position);
}

#include "Rtxdi/GI/SpatioTemporalResampling.hlsli"

RTXDI_ReservoirBufferParameters reservoir_layout() {
    RTXDI_ReservoirBufferParameters layout = (RTXDI_ReservoirBufferParameters)0;
    // One 16 by 16 SDK tile per array. Only the first pixel is dispatched.
    layout.reservoirBlockRowPitch = 256u;
    layout.reservoirArrayPitch = 256u;
    return layout;
}

RTXDI_GIReservoir sample_candidate() {
    return RTXDI_MakeGIReservoir(float3(0, 0, 2), float3(0, 0, -1), float3(1, 2, 3), 0.25f);
}

[numthreads(1, 1, 1)]
void write_candidate() {
    RTXDI_StoreGIReservoir(sample_candidate(), reservoir_layout(), 0u, 0u);
}

[numthreads(1, 1, 1)]
void reuse_candidate() {
    RTXDI_RuntimeParameters runtime = (RTXDI_RuntimeParameters)0;
    RTXDI_GISpatioTemporalResamplingParameters opts = (RTXDI_GISpatioTemporalResamplingParameters)0;
    opts.depthThreshold = 0.01f;
    opts.normalThreshold = 0.9f;
    opts.biasCorrectionMode = RTXDI_BIAS_CORRECTION_BASIC;
    opts.maxHistoryLength = 4u;
    opts.maxReservoirAge = 8u;
    RTXDI_RandomSamplerState rng = RTXDI_InitRandomSampler(0u, 1u, 1u);
    RTXDI_GIReservoir updated = RTXDI_GISpatioTemporalResampling(
        0u, RAB_GetGBufferSurface(0, false), 0u, 0, sample_candidate(), rng, runtime,
        reservoir_layout(), opts);
    RTXDI_StoreGIReservoir(updated, reservoir_layout(), 0u, 1u);
}
