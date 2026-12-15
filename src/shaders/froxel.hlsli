// Each cell stores the scattering source and local extinction. Reproject
// these quantities before front-to-back integration, never optical depth
// accumulated along the previous eye ray.
struct Medium{
    float4x4 previous;
    float4 eye;
    float4 spheres[4];
    float4 densities;
    float4 info;
};
