// One film sample and one built-in filter, with no separate coverage output.
// Primary attachments are complete before a possible Local suspension.
// Radiance and hit distances belong to the lane that finishes the path.
#if !TI_LOCAL_RESUME
void ti_filter_primary(uint2 p,TiSignals g){
    float3 n=ti_filter_unit(g.normal);
    float2 mv=g.screen.xy;
    float z=g.screen.z;
    float2 shift=asfloat(TI_RAW(26).xy);
    float2 flow=ti_filter_flow(mv,shift,settings.region.xy);
#if TI_RR_OUTPUT
    optical_guides[p]=g.optical_target;
    surface_nr[p]=float4(n,g.roughness);
    surface_base[p]=float4(g.albedo,0);
    surface_f0[p]=float4(g.f0,0);
    rr_depth[p]=z;
    rr_motion[p]=flow;
    // RR takes the reflection vector even when transmission sets the distance.
    rr_reflection[p]=g.specular_distance>0?ti_filter_flow(g.motion,shift,settings.region.xy):0;
#else
    // With no secondary optical tracking, NRD always takes surface motion.
    nrd_motion[p]=float4(flow,0,0);
    nrd_depth[p]=float4(z,0,0,0);
    nrd_normal[p]=ti_filter_normal(n,g.roughness);
#endif
}
#endif
#if TI_RR_OUTPUT
// Split-sum environment BRDF fit (Lazarov / Karis). The RR reflectance
// guide is directional. Keep normal-incidence F0 for physical shading
// and plugins that consume the original material parameters.
float3 ti_rr_reflectance(float3 f0,float roughness,float noV){
    float4 r=float4(1,0.0425f,1.04f,-0.04f)
        +roughness*float4(-1,-0.0275f,-0.572f,0.022f);
    float a=min(r.x*r.x,exp2(-9.28f*saturate(noV)))*r.x+r.y;
    float2 ab=r.zw+float2(-1.04f,1.04f)*a;
    return saturate(f0*ab.x+ab.y*saturate(50.f*f0.g));
}
void ti_filter_rr(uint2 p,float4 target,float4 sum,float diffuse,float gloss){
    // Negative ID carries the analytic primary sun, not an optical hit.
    if(target.x<0)sum.rgb-=target.yzw;
    rr_hdr[p]=clamp(sum,0,65504);
    rr_specular[p]=target.x>=0 && target.w>0?target.w:gloss;
    rr_diffuse[p]=diffuse;
}
#else
void ti_filter_nrd(uint2 p,float z,float valid,float4 surface,float distance,float4 d,float4 s){
    float3 tint=max(0.02f,surface.rgb);
    if(distance>0)s.w=distance;
    nrd_base[p]=float4(tint,z<65000 && valid==1?1:0);
    nrd_diffuse[p]=pack_signal(float4(d.rgb/tint,d.w),z,1);
    nrd_specular[p]=pack_signal(s,z,surface.w);
}
#endif
