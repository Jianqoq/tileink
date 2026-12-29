HySurface hy_decode(inout TiHit hit,float3 v,bool primary,float diameter) {
    HySurface m=(HySurface)0;
    if (hit.t<0) return m;
    float4 s[16],uv;
    float3 derivatives[2];
    TiFootprint footprint=(TiFootprint)0;
    if(primary) footprint=ti_camera_frame(hit.position,v,hit.normal);
#if TI_RESOLVE_AT_MATERIAL
    // Recover position and the geometric normal from the same posed
    // vertices used for shading. Later bounces consume the updated hit.
    float3 departure;
    if(!ti_path_material(hit,v,diameter,footprint,derivatives,s,uv,departure,!primary)) return m;
#else
    if(!ti_path_material(hit,v,diameter,footprint,derivatives,s,uv)) return m;
#endif
    m.g=hit.normal;
    m.n=hy_unit(s[12].xyz,m.g);
    if(dot(m.n,m.g)<0)m.n=-m.n;
    if(dot(m.n,v)<=0)m.n=m.g;
    m.depth=hy_project(12u,hit.position).w;
    m.color=saturate(s[0].rgb);
    m.metal=saturate(s[1].x);
    m.rough=saturate(s[1].y);
    m.eta=max(s[3].z,1.0f);
    float f=(m.eta-1)/(m.eta+1);
    m.f0=lerp(f*f*saturate(s[4].rgb*s[4].w),m.color,m.metal);
    m.transmit=saturate(s[8].z);
    m.back=saturate(s[10].w);
    m.backTint=saturate(s[10].rgb);
    m.live=(uint(s[1].w)&2u)==0u?1:0;
    m.emission=hy_clean(s[2].rgb*s[2].w+(1-m.live)*s[0].rgb);
    m.row=s[14].x;
    m.slot=float(hit.obj);
    m.boundary=uint(s[14].z>0) | (uint(s[8].w>0)<<1u) | ((uint(s[1].w)&16u)>>2u);
    return m;
}
#if HY_GBUFFER
HySurface hy_gbuffer(uint2 p) {
#if HY_ENCLOSED
    if(!any(p))hy_store_sensor_volumes();
#endif
    float4 position=TI_LOAD(receivers,hy_plane(p,3));
    HySurface m=(HySurface)0;
    if(position.w>0) {
        float4 face=TI_LOAD(receivers,hy_plane(p,1));
        float4 geom=TI_LOAD(receivers,p);
        TiHit h=(TiHit)0;
        h.normal=geom.xyz; h.t=geom.w;
        h.position=position.xyz;
        h.obj=uint(face.x); h.prim=uint(face.y); h.uv=face.zw;
        m=hy_decode(h,normalize(HY_CAMERA-h.position),true,ti_camera_cone(h.position).x);
    }
#if HY_NRD_GUIDES
    hy_denoise_guides(p,m);
#endif
    TI_STORE(p,float4(m.n,m.depth));
#if HY_COMPACT || HY_TAGGED
    // 14-bit object, 10-bit material, three interface flags and liveness.
    // Bit 28 keeps the bitcast finite and normal for every payload.
    uint payload=0x10000000u|(uint(m.slot)<<14u)|(uint(m.row)<<4u)|(m.boundary<<1u)|uint(m.live);
#if HY_COMPACT
    TI_STORE(hy_tile(p,1),float4(m.color,asfloat(payload)));
    TI_STORE(hy_tile(p,2),float4(m.emission,0));
#else
    TI_STORE(hy_tile(p,1),float4(m.rough,m.metal,m.transmit,asfloat(payload)));
    TI_STORE(hy_tile(p,2),float4(m.color,m.back));
    TI_STORE(hy_tile(p,3),float4(m.f0,m.eta));
    TI_STORE(hy_tile(p,4),float4(m.emission,float(hy_rgb8(m.backTint))));
#endif
#else
    TI_STORE(hy_tile(p,1),float4(m.color,m.metal));
    TI_STORE(hy_tile(p,2),float4(m.f0,m.rough));
    TI_STORE(hy_tile(p,3),float4(m.emission,m.transmit));
    TI_STORE(hy_tile(p,4),float4(m.g,m.eta));
    // Same finite bitcast as the tagged record, using bits 4..27 for
    // the transmission filter. Exact black is a valid channel here.
    uint flags=0x10000000u|(hy_rgb8(m.backTint)<<4u)|(m.boundary<<1u)|uint(m.live);
    TI_STORE(hy_tile(p,5),float4(m.back,m.row,asfloat(flags),m.slot));
#endif
    return m;
}
#endif
