// Core and full material atlases place roughness in tile 1. Normal and
// validity live in tiles 2/3 or 12/14. Unknown materials keep the full budget.
void assign_draws(uint2 p) {
    uint2 size = settings.region.xy;
    uint w, h;
    evaluated.GetDimensions(w, h);
    uint2 n = p + uint2(0, h-size.y);
    float valid = evaluated.Load(int3(n+uint2(w/2,0),0)).w;
    uint lo = settings.region.z, hi = settings.region.w;
    uint count = hi;
    if (valid > 0) {
        float rough = evaluated.Load(int3(p+uint2(size.x,0),0)).y;
        float3 shading = evaluated.Load(int3(n,0)).xyz;
        float3 base_normal = read_attr(geo,p,0,size).xyz;
        // Concentrate trials on smooth finishes and large normal-map variation.
        float detail = saturate(max(1.0 - rough, length(shading - base_normal)));
        count = lo + uint(round((hi-lo)*detail));
    }
    dst[p]=float4(count,0,0,0);
}
