HySurface hy_decode(inout TiHit hit,float3 v,bool primary,float diameter,inout TiFootprint footprint) {
    HySurface m=(HySurface)0;
    if (hit.t<0) return m;
    float4 s[16],uv;
    float3 derivatives[2];
    if(primary) footprint=ti_camera_frame(hit.position,v,hit.normal);
#if TI_RESOLVE_AT_MATERIAL
    // Recover position and the geometric normal from the same posed
    // vertices used for shading. Later bounces consume the updated hit.
    bool rebuild=!primary;
#else
    const bool rebuild=false;
#endif
    float3 departure;
    if(!ti_path_material(hit,v,diameter,footprint,derivatives,s,uv,departure,rebuild)) return m;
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
HySurface hy_decode(inout TiHit hit,float3 v,bool primary,float diameter) {
    TiFootprint footprint=(TiFootprint)0;
    return hy_decode(hit,v,primary,diameter,footprint);
}
#if HY_GBUFFER
// D111. An object can stay in view while rotating through a different
// lighting lobe. Test its normal against the previous pixel footprint,
// not against a fixed angular speed or total camera velocity.
bool hy_changed_orientation(uint2 p,HySurface m,float3 pos,float2 v) {
    float2 q=float2(p)+v;
    if(!HY_HISTORY || m.live<=0 || !hy_inside(q))return false;
    float4 clip=hy_project(16u,pos);
    if(clip.w<=0)return true;
    if(all(abs(hy_pixel(clip)-q)<=0.5f))return false;

    uint2 at=uint2(floor(q+0.5f));
    HySurface old=hy_load(previous_g,at);
    if(m.slot!=old.slot || m.row!=old.row || old.live<=0)return true;
    float3 delta=m.n-old.n;
    // Ignore normal roundoff on flat surfaces. Limit the footprint to
    // the same depth/normal neighborhood as spatial direct reuse.
    float spread2=1e-10f;
    [unroll]for(int i=0;i<4;i++){
        int2 tap=int2(at)+(i<2?int2(i==0?1:-1,0):int2(0,i==2?1:-1));
        if(any(tap<0) || any(tap>=int2(HY_SIZE)))continue;
        float4 n=TI_LOAD(previous_g,uint2(tap));
        float3 diff=n.xyz-old.n;
        if(n.w>0 && abs(n.w-old.depth)<max(0.001f,0.02f*old.depth) && dot(n.xyz,old.n)>0.94f)
            spread2=max(spread2,dot(diff,diff));
    }
    return dot(delta,delta)>spread2;
}
HySurface hy_gbuffer(uint2 p,out bool relit) {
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
    float2 motion=TI_LOAD(receivers,hy_plane(p,2u)).xy;
    relit=hy_changed_orientation(p,m,position.xyz,motion);
#if HY_NRD_GUIDES
    // The five-image bridge has no confidence texture. Signal an invalid
    // radiance correspondence only to NRD. Keep true motion for AA.
    hy_write_guides(p,m,relit?-2.f*float2(HY_SIZE):motion);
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
