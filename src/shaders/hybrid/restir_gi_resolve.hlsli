float3 hy_gather(uint2 p, HySurface m, float ao, out float firstHit) {
    float4 candidate=TI_LOAD(bounce_ray,p);
#if HY_NRC_GATHER
    // The SDK output supplies RGB. The matching trace prefix owns distance.
#if HY_COMBINED
    firstHit=TI_LOAD(nrc_distance,p).w;
#else
    firstHit=0;
#endif
    return hy_clean(candidate.rgb);
#else
    firstHit=candidate.w;
    return candidate.rgb;
#endif
}
