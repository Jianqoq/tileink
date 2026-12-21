// Shared full-precision receiver state, 112 bytes plus 16 for guiding.
#if (TI_WAVEFRONT || TI_LOCAL) && (TI_SIGNALS || TI_GUIDING)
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
#if TI_COVERAGE
    path_state.Store(a+104,uint(g.other_surface));
#endif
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
#if TI_COVERAGE
    g.other_surface=path_state.Load(a+104)!=0;
#endif
    primary=asfloat(path_state.Load3(a+72));fraction=asfloat(path_state.Load3(a+84));
}
#endif
// Only survivors write state. A queue entry is the pixel ID, never a
// pointer to a CPU path. All offsets (including the stride) are in bytes.
#if TI_WAVEFRONT
void ti_suspend(uint id,TiHit hit,bool found,float3 origin,float3 view,float3 beta,
    float3 sum,float pdf,bool atom,bool refracted,TiMedia media,float3 receiver,float3 receiver_n,float2 cone,TiFootprint frame,
    TiSignals g,float3 primary,float3 fraction){
    uint a=id*TI_RAW(3).w;
    path_state.Store4(a,uint4(asuint(hit.position),hit.obj));
    path_state.Store4(a+16,uint4(asuint(hit.normal),hit.prim));
    path_state.Store4(a+32,asuint(float4(origin,hit.t)));
    path_state.Store4(a+48,asuint(float4(view,pdf)));
    // The glass exemption follows the path across dispatches, even after
    // leaving the medium. Bit 2 is free in the existing continuation word.
    uint flags=uint(atom)|uint(found)*2u|uint(refracted)*4u|uint(g.split)*8u|uint(any(fraction>0))*16u;
    path_state.Store4(a+64,uint4(asuint(beta),flags));
    path_state.Store4(a+80,uint4(asuint(sum),media.depth));
    path_state.Store4(a+96,asuint(float4(hit.uv,cone)));
    path_state.Store3(a+112,asuint(receiver));
    path_state.Store3(a+124,asuint(receiver_n));
    a+=144;
#if !TI_SURFACE_ONLY
    [loop]for(uint i=0;i<media.depth;i++)path_state.Store2(a+i*8,uint2(media.ids[i],asuint(media.indices[i])));
    a+=64;
#endif
#if !TI_NO_MAPS
    path_state.Store3(a,asuint(frame.dx));
    path_state.Store3(a+12,asuint(frame.dy));
    path_state.Store3(a+24,asuint(frame.vx));
    path_state.Store3(a+36,asuint(frame.vy));
    a+=48;
#endif
#if TI_SIGNALS || TI_GUIDING
    ti_save_guides(a,g,primary,fraction);
#endif
#if TI_SORTED
    uint row=objects.Load(88+80*hit.obj);
    bool complex_lobe=row<TI_ROWS(0).y &&
        (read_image(0,int2(8,row)).z>0 || read_image(0,int2(1,row)).x>0.5f);
    ti_enqueue(id,complex_lobe);
#else
    ti_enqueue(id,found);
#endif
}
void ti_resume(uint id,out TiHit hit,out bool found,out float3 origin,out float3 view,
    out float3 beta,out float3 sum,out float pdf,out bool atom,out bool refracted,inout TiMedia media,out float3 receiver,out float3 receiver_n,
    out float2 cone,out TiFootprint frame,inout TiSignals g,inout float3 primary,
    inout float3 fraction){
    uint a=id*TI_RAW(3).w;
    uint4 x=path_state.Load4(a),n=path_state.Load4(a+16);
    hit.position=asfloat(x.xyz);hit.obj=x.w;
    hit.normal=asfloat(n.xyz);hit.prim=n.w;
    float4 o=asfloat(path_state.Load4(a+32)),d=asfloat(path_state.Load4(a+48));
    origin=o.xyz;hit.t=o.w;view=d.xyz;pdf=d.w;
    uint4 weight=path_state.Load4(a+64),color=path_state.Load4(a+80);
    beta=asfloat(weight.xyz);atom=(weight.w&1u)!=0;found=(weight.w&2u)!=0;
    refracted=TI_ROULETTE!=0 && (weight.w&4u)!=0;
    g.split=(weight.w&8u)!=0;
    fraction=(weight.w&16u)!=0?1:0;
    sum=asfloat(color.xyz);media.depth=color.w;
    float4 uv=asfloat(path_state.Load4(a+96));hit.uv=uv.xy;cone=uv.zw;
    receiver=asfloat(path_state.Load3(a+112));
    receiver_n=asfloat(path_state.Load3(a+124));
    a+=144;
#if !TI_SURFACE_ONLY
    [loop]for(uint i=0;i<media.depth;i++){
        uint2 e=path_state.Load2(a+i*8);media.ids[i]=e.x;media.indices[i]=asfloat(e.y);
    }
    a+=64;
#endif
    frame=(TiFootprint)0;
#if !TI_NO_MAPS
    frame.dx=asfloat(path_state.Load3(a));frame.dy=asfloat(path_state.Load3(a+12));
    frame.vx=asfloat(path_state.Load3(a+24));frame.vy=asfloat(path_state.Load3(a+36));
    a+=48;
#endif
#if TI_SIGNALS || TI_GUIDING
    ti_load_guides(a,g,primary,fraction);
#endif
}
#endif
