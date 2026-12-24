// Homogeneous, piecewise-constant media. The innermost live object owns
// the segment. World space metres are also the units of the material distances.
struct TiVolume {
    float3 absorption,albedo;
    float rate;
};
TiVolume ti_volume(TiMedia media){
    TiVolume v=(TiVolume)0;
#if !TI_STANDARD && !TI_OPEN_ONLY
    if(media.depth==0u)return v;
    uint row=objects.Load(88+80*media.ids[ti_media_top(media.depth)]);
    float4 filter=read_image(0,int2(9,row));
    v.absorption=-log(clamp(filter.rgb,1e-35f,1))*filter.w;
#if !TI_NO_SCATTERING
    float4 scatter=read_image(0,int2(11,row));
    v.rate=scatter.w;
    v.albedo=saturate(scatter.rgb);
#endif
#endif
    return v;
}
float3 ti_beer(TiVolume medium,float distance,bool shadow){
#if TI_SURFACE_ONLY || TI_OPEN_ONLY
    return 1.0f;
#else
    // A free flight already samples exp(-rate * t). Only deterministic
    // next-event connections need this factor in addition to absorption.
    return exp(-(medium.absorption+(shadow?medium.rate:0))*distance);
#endif
}
float3 ti_phase_direction(float2 u){
    float z=1-2*u.x,s,c;
    sincos(6.28318530718f*u.y,s,c);
    return float3(float2(s,c)*sqrt(saturate(1-z*z)),z);
}
