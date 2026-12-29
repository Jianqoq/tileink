
#if STAGE_pack_shadow
// SIGMA has one emitter and one angular radius. The open sentinel is
// distinct from a blocker at zero distance. Alpha coverage stays separate.
void pack_shadow(uint2 p){
    SurfaceH m=surface_h(p);
    guides_h(p,m);
    float visibility=TI_LOAD(signal_in,p).w;
    float t=TI_LOAD(signal_in,p+uint2(0,SIZE.y)).x;
    float radius=visibility>0||t>=HALF_H?HALF_H:min(.5*t*tan(KEY_AXIS.w),32768.);
    hy_signal_out[p]=float4(radius,0,0,0);
}
#else
void pack_diffuse(uint2 p){
    SurfaceH m=surface_h(p);
    guides_h(p,m);
    // RELAX consumes linear, demodulated radiance and absolute distance.
    // Cascade irradiance never enters this buffer.
    hy_signal_out[p]=min(max(TI_LOAD(signal_in,p),0),HALF_H);
}
#endif
