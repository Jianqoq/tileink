float3 hy_gather(uint2 p, HySurface m, float ao, out float firstHit) {
    float4 candidate=TI_LOAD(bounce_ray,p);
    firstHit=candidate.w;
    return candidate.rgb;
}
