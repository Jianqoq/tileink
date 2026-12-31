// NRD v4.18.0, NVIDIA (D1 in docs/native/research-credits.md).
// Five-image Tileink NRD ABI. These conversions operate on linear signals.
// Combined Beauty uses one specular signal for both optical paths.
// First-hit emission and separate diagnostic layers stay independent.
#if HY_NRD_GUIDES
void hy_write_guides(uint2 p,HySurface m,float2 v) {
    v+=asfloat(TI_RAW(1u).zw)-asfloat(TI_RAW(22u).xy);
    float2 mv=0;
    if(HY_HISTORY && m.depth>0)
        mv=all(abs(v)<1e6f) ? clamp(v/float2(HY_SIZE),-2,2) : (!HY_RESERVOIR_HISTORY ? 2.f : 0.f);
    float3 n=hy_unit(m.n,float3(0,0,1));
    float rough=max(m.rough,1.5f/512);
    float3 packed=float3(hy_planar(n),0.5f+0.5f*(n.z<0?-rough:rough));
    hy_motion_out[p]=float4(mv,0,0);
    // R10G10B10A2. Keep the original single material unless explicitly
    // requested. Classify by shading properties, never by object name.
    float surface=m.back>0 ? 3 : (m.transmit>0 ? 2 : (m.metal>=0.5f ? 1 : 0));
    hy_normal_out[p]=float4(packed,HY_CLASS_GUIDE ? surface/3 : 0);
    hy_depth_out[p]=float4(m.live>0?min(m.depth,65504):65504,0,0,0);
}
void hy_denoise_guides(uint2 p,HySurface m) {
    hy_write_guides(p,m,TI_LOAD(receivers,hy_plane(p,2)).xy);
}
#endif
#if HY_DIRECT && HY_PACK_SIGNAL
void hy_penumbra(uint2 p, float t,float lit) {
    float radius=0.5f*asfloat(TI_RAW(4u).w)*t;
    // SIGMA_SHADOW is binary. A transmitting hit is open for this mask.
    // Treating it as blocked darkens its fully lit neighbors even if we
    // later restore the exact transmission at the hit itself.
    float value=lit>0 || t>=65504 ? 65504:min(32768,radius);
    hy_signal_out[p]=float4(value,0,0,0);
}
#endif
#if HY_PACK_SIGNAL
float4 hy_pack_reblur(float3 rgb,float hit) {
    rgb=clamp(rgb,0,65504);
    float luma=dot(rgb,float3(0.25f,0.5f,0.25f));
    return float4(luma,(rgb.r-rgb.b)*0.5f,rgb.g-luma,hit);
}
float hy_reblur_range(float depth,float rough) {
    float spread=sqrt(rough)*(1-exp2(-200*rough*rough));
    float3 scale=HY_HIT_SCALE;
    return (scale.x+scale.y*depth)*lerp(scale.z,1,spread);
}
#endif
#if HY_PACK_SIGNAL && (HY_AMBIENT || HY_COMBINED)
void hy_diff_signal(uint2 p,float4 light,float depth) {
    // Diffuse has a hemispherical lobe, so use roughness 1 for hit normalization.
    // This is the same view depth as the receiver used by REBLUR.
    float range=hy_reblur_range(max(0,depth),1);
    hy_signal_out[p]=hy_pack_reblur(light.rgb,clamp(light.w/range,0.0001f,1));
}
#endif
#if HY_RESOLVE && HY_PACK_SIGNAL
void hy_spec_signal(uint2 p,HySurface m,float4 ray) {
    float range=hy_reblur_range(m.depth,m.rough);
    float hit=ray.w>0 ? clamp(ray.w/range,0.0001f,1) : 1;
    // The SDK uses zero exclusively for an untraced sample. Real misses
    // keep the maximum distance so that they cannot invent reflected light.
    if(HY_REPAIR_HITS && ray.w<0)hit=0;
    hy_signal_out[p]=hy_pack_reblur(ray.rgb/max(0.025f,m.f0),hit);
}
#endif
