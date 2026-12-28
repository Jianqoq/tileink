// Five-image Tileink NRD ABI. These conversions operate on linear signals.
// The independent transmission and emission terms never enter the filters.
#if HY_NRD_GUIDES
void hy_denoise_guides(uint2 p) {
    HySurface m=hy_load(gbuf,p);
    float2 v=TI_LOAD(receivers,hy_plane(p,2)).xy;
    v+=asfloat(TI_RAW(1u).zw)-asfloat(TI_RAW(22u).xy);
    float2 mv=HY_HISTORY && m.depth>0 && all(abs(v)<1e6f) ? clamp(v/float2(HY_SIZE),-2,2) : 0;
    float3 n=hy_unit(m.n,float3(0,0,1));
    float2 planar=n.xy/dot(abs(n),1.0f.xxx);
    float rough=max(m.rough,1.5f/512);
    float3 packed=float3(planar.x+planar.y,planar.y-planar.x,n.z<0?-rough:rough);
    hy_motion_out[p]=float4(mv,0,0);
    // R10G10B10A2. Keep the original single material unless explicitly
    // requested. Classify by shading properties, never by object name.
    float surface=m.back>0 ? 3 : (m.transmit>0 ? 2 : (m.metal>=0.5f ? 1 : 0));
    hy_normal_out[p]=float4(packed*0.5f+0.5f,HY_CLASS_GUIDE ? surface/3 : 0);
    hy_depth_out[p]=float4(m.live>0?min(m.depth,65504):65504,0,0,0);
}
#endif
#if HY_PENUMBRA
void hy_penumbra(uint2 p) {
    float t=TI_LOAD(sunlight,hy_plane(p,1)).w;
    float lit=TI_LOAD(sunlight,p).w;
    float radius=0.5f*asfloat(TI_RAW(4u).w)*t;
    // SIGMA_SHADOW is binary. A transmitting hit is open for this mask.
    // Treating it as blocked darkens its fully lit neighbors even if we
    // later restore the exact transmission at the hit itself.
    float value=lit>0 || t>=65504 ? 65504:min(32768,radius);
    hy_signal_out[p]=float4(value,0,0,0);
}
#endif
#if HY_DIFF_SIGNAL
void hy_diff_signal(uint2 p) {
    // RELAX accepts linear radiance and the actual light distance, in
    // world units. The primary camera depth is already a separate guide.
    float4 light=TI_LOAD(sunlight,hy_plane(p,2u));
    hy_signal_out[p]=float4(min(light.xyz,65504),clamp(light.w,1.e-5f,65504));
}
#endif
#if HY_SPEC_SIGNAL
void hy_spec_signal(uint2 p) {
    HySurface m=hy_load(gbuf,p);
    float4 ray=TI_LOAD(resolved,p);
    float3 rgb=clamp(ray.rgb/max(0.025f,m.f0),0,65504);
    float luma=dot(rgb,float3(0.25f,0.5f,0.25f));
    float spread=sqrt(m.rough)*(1-exp2(-200*m.rough*m.rough));
    float3 scale=HY_HIT_SCALE;
    float range=(scale.x+scale.y*m.depth)*lerp(scale.z,1,spread);
    float hit=ray.w>0 ? clamp(ray.w/range,0.0001f,1) : 1;
    // The SDK uses zero exclusively for an untraced sample. Real misses
    // keep the maximum distance so that they cannot invent reflected light.
    if(HY_REPAIR_HITS && ray.w<0)hit=0;
    hy_signal_out[p]=float4(luma,(rgb.r-rgb.b)*0.5f,rgb.g-luma,hit);
}
#endif
