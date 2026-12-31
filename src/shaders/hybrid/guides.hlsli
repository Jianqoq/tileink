// Native and scaled AA integrations use the existing reconstruction ABI:
// previous minus current in unjittered UV, reversed device Z and linear HDR.
#if HY_GUIDES
void hy_write_guides(uint2 p,float viewZ,bool mirror,float3 rgb) {
    float2 clips=asfloat(TI_RAW(1u).xy);
    float2 velocity=viewZ>0?TI_LOAD(receivers,hy_plane(p,2)).xy:hy_sky_velocity(p);
    velocity+=asfloat(TI_RAW(1u).zw)-asfloat(TI_RAW(22u).xy);
    float2 motion=0;
    if(HY_HISTORY)
        motion=all(abs(velocity)<1e6f) ? clamp(velocity/float2(HY_SIZE),-2,2) : (!HY_RESERVOIR_HISTORY && viewZ>0 ? 2.f : 0.f);
#if HY_VIRTUAL_GUIDES
    // External AA must follow the same virtual image as diffuse NRD (M1).
    if(mirror) {
        viewZ=TI_LOAD(virtual_depth,p).x;
        motion=TI_LOAD(virtual_motion,p).xy;
    }
#endif
    float depth=viewZ>0?saturate((clips.y-viewZ)*clips.x/((clips.y-clips.x)*viewZ)):0;
    hy_motion_out[p]=float4(motion,0,0);
    hy_depth_out[p]=float4(depth,0,0,0);
    hy_hdr_out[p]=float4(min(65504,hy_clean(rgb)),1);
}
#if !HY_COMPOSE_GUIDES
void hy_guides(uint2 p) {
    bool mirror=false;
#if HY_VIRTUAL_GUIDES
    if(TI_RAW(40u).w!=0u)mirror=hy_mirror_demodulation(hy_load(gbuf,p));
#endif
    hy_write_guides(p,TI_LOAD(gbuf,p).w,mirror,TI_LOAD(linear_now,p).rgb);
}
#endif
#endif
#if HY_RECONSTRUCTED
void hy_reconstructed(uint2 p) {
    TI_STORE(p,float4(hy_clean(TI_LOAD(hy_upscaled,p).rgb),1));
}
#endif
