// Shared full-precision receiver state, 112 bytes plus 16 for guiding.
#if TI_LOCAL && (TI_SIGNALS || TI_GUIDING)
void ti_save_guides(uint a,TiSignals g,float3 primary,float3 fraction){
#if TI_GUIDING
    path_state.Store3(a+112,asuint(g.proposal));
#endif
    path_state.Store4(a,asuint(float4(g.normal,g.roughness)));
    path_state.Store4(a+16,asuint(float4(g.diffuse,g.distance)));
    path_state.Store4(a+32,asuint(float4(g.f0,g.specular_distance)));
    path_state.Store3(a+48,asuint(g.albedo));
    path_state.Store3(a+60,asuint(g.emission));
    path_state.Store3(a+72,asuint(primary));
    path_state.Store3(a+84,asuint(fraction));
    path_state.Store2(a+96,asuint(g.motion));
}
void ti_load_guides(uint a,inout TiSignals g,out float3 primary,out float3 fraction){
#if TI_GUIDING
    g.proposal=asfloat(path_state.Load3(a+112));
#endif
    float4 r=asfloat(path_state.Load4(a)),s=asfloat(path_state.Load4(a+16)),f=asfloat(path_state.Load4(a+32));
    g.normal=r.xyz;g.roughness=r.w;g.diffuse=s.xyz;g.distance=s.w;
    g.f0=f.xyz;g.specular_distance=f.w;
    g.albedo=asfloat(path_state.Load3(a+48));g.emission=asfloat(path_state.Load3(a+60));
    g.motion=asfloat(path_state.Load2(a+96));
    primary=asfloat(path_state.Load3(a+72));fraction=asfloat(path_state.Load3(a+84));
}
#endif
