
#if STAGE_pack_shadow
// The key visibility pass encodes the half-width and open sentinel.
// Back-facing samples and unsupported visibility have zero input.
void pack_shadow(uint2 p){
    SurfaceH m=surface_h(p);
    guides_h(p,m);
    float radius=TI_LOAD(signal_in,p+uint2(0,SIZE.y)).y;
    hy_signal_out[p]=float4(radius,0,0,0);
}
#else
void pack_diffuse(uint2 p){
    SurfaceH m=surface_h(p);
    guides_h(p,m);
    float4 direct=TI_LOAD(signal_in,p);
    // H33. Diffuse REBLUR normalizes distance with roughness 1.
    // RELAX takes the same radiance and absolute distance.
    hy_signal_out[p]=FILTERS.z==DIFFUSE_REBLUR?
        reblur_signal(direct.rgb,direct.w,m.depth,1.):
        min(max(direct,0),HALF_H);
}
#endif
