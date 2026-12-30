
// Material, vertex, opacity and procedural hooks are the engine's shared
// ones. Only the visible hit is encoded in the screen-space G-buffer.
struct Patch {
    SurfaceH m;
    float3 x,ng,v;
    uint2 primitive;
    float2 bary;
};
struct Boundary {
    float dispersion;
    TiVolume volume;
    uint material;
#if STAGE_trace_sample
    float normal_change_sq;
#endif
};

bool psr_planar_interface_h(Patch s,Boundary b){
    return b.volume.rate==0 &&
#if !REFRACTION_PSR || !PRISM
        b.dispersion==0 &&
#endif
        (s.m.flags&(SURFACE_CURVED|SURFACE_SHEET|SURFACE_OPEN))==0u &&
        dot(s.m.n,s.ng)>0.99999;
}
// Shared by exact planar PSR and subpixel visibility queries.
bool psr_interface_h(Patch s,Boundary b){
    return s.m.rough==0&&psr_planar_interface_h(s,b);
}
float coverage_receiver_key_h(uint object,bool enclosed){
    return (enclosed?-1.:1.)*float(object+1u);
}

#if CAUSTIC_PRIMARY || STAGE_plan_caustic || STAGE_trace_caustic
bool beam_receiver_h(SurfaceH s){
    return s.glass==0 && s.back==0 && s.metal<1 && any(s.albedo>0);
}
#endif

#if HAVE_HITS
TiHit primary_hit(uint2 p){
    TiHit h=(TiHit)0;
    float4 id=receiver(p,1);
    float4 normal=receiver(p,0);
    h.normal=normal.xyz;
    h.t=normal.w;
    h.obj=uint(id.x);
    h.prim=uint(id.y);
    h.uv=id.zw;
    h.position=position_h(p).xyz;
    return h;
}
#endif
Patch decode_footprint_h(inout TiHit h,float3 v,float diameter,TiFootprint fp,out Boundary glass,out float3 dn[2],bool rebuild){
    Patch s=(Patch)0;
    s.v=v;
    s.primitive=uint2(h.obj,h.prim);
    s.bary=h.uv;
    glass=(Boundary)0;
    float4 a[16];
    float4 uv;
    float3 departure;
    bool valid=ti_path_material(h,v,diameter,fp,dn,a,uv,departure,rebuild);
    if(rebuild&&!valid)ti_resolve_geometry(h,-v,true);
    s.x=h.position;s.ng=h.normal;
    if(!valid)return s;
    SurfaceH m=(SurfaceH)0;
    m.depth=depth_at(s.x);
    m.n=dot(a[12].xyz,v)>0 && dot(a[12].xyz,s.ng)>0?normalize(a[12].xyz):s.ng;
    m.albedo=max(0,a[0].rgb);
    m.rough=saturate(a[1].y);
    m.metal=saturate(a[1].x);
    m.emit=max(0,a[2].rgb*a[2].w);
    m.spec=saturate(a[4].rgb*a[4].w);
    m.ior=max(1,a[3].z);
    m.glass=saturate(a[8].z);
    m.back=saturate(a[10].w);
    m.back_color=max(0,a[10].rgb);
    if(a[8].w<=0)m.flags|=SURFACE_SHEET;
    if((uint(a[1].w)&16u)!=0)m.flags|=SURFACE_OPEN;
    glass.dispersion=a[3].w;
    glass.volume.absorption=-log(clamp(a[9].xyz,1.e-35,1))*a[9].w;
    glass.volume.albedo=saturate(a[11].xyz);
    glass.volume.rate=max(0,a[11].w);
    if(a[14].z>0)m.flags|=SURFACE_FRONT;
    if((uint(a[1].w)&TI_GLASS_BSDF)!=0)m.flags|=SURFACE_TRANSPORT;
    if((uint(a[1].w)&2u)!=0){
        m.emit+=m.albedo;
        m.albedo=0;m.glass=0;m.spec=0;m.metal=0;
        m.flags|=SURFACE_FLAT;
    }
#if CAUSTIC_PRIMARY
    // Classify before quantizing the G-buffer's transmission coefficients.
    if(beam_receiver_h(m))m.flags|=SURFACE_BEAM_RECEIVER;
#endif
    float normal_change_sq=dot(dn[0],dn[0])+dot(dn[1],dn[1]);
    if(normal_change_sq>1e-16)m.flags|=SURFACE_CURVED;
#if STAGE_trace_sample
    glass.normal_change_sq=normal_change_sq;
#endif
    glass.material=uint(a[14].x);
    s.m=m;
    return s;
}
Patch decode_footprint_h(TiHit h,float3 v,float diameter,TiFootprint fp,out Boundary glass,out float3 dn[2]){
    return decode_footprint_h(h,v,diameter,fp,glass,dn,false);
}
Patch decode_hit(TiHit h,float3 v,float diameter,bool camera,out Boundary glass){
    TiFootprint fp=(TiFootprint)0;
    if(camera)fp=ti_camera_frame(h.position,v,h.normal);
    float3 dn[2];
    return decode_footprint_h(h,v,diameter,fp,glass,dn);
}
Patch decode_hit(TiHit h,float3 v,float diameter){
    Boundary unused;
    return decode_hit(h,v,diameter,false,unused);
}
#if HAVE_G
Patch from_screen(uint2 p){
    Patch s;
    s.m=surface_h(p);
    s.x=position_h(p).xyz;
    s.ng=geom_h(p);
    s.v=toward_eye(s.x);
    float4 id=receiver(p,1);
    s.primitive=uint2(id.xy);
    s.bary=id.zw;
    return s;
}
#endif

// Anchor to the primitive and let the shared query code reject the
// departure primitive and its numerical edge only [H10].
bool closest_h(Patch s,float3 d,out TiHit h){
    return ti_closest_from(s.x,d,0,INF_H,255u,s.primitive,h);
}
float3 micro_normal(SurfaceH m,float3 v,float2 u){
    if(m.rough<=0)return m.n;
    float alpha=max(m.rough*m.rough,.001);
    return around_h(m.n,ti_visible_normal(along_h(m.n,v),alpha.xx,sqrt(u.x)*azimuth(u.y)));
}
float smith_exit_h(float nl,float a2){
    if(nl<=0)return 0;
    return 2*nl/(nl+sqrt(nl*nl*(1-a2)+a2));
}
float ggx_ndf_h(float nh,float a2){
    float len=nh*nh*a2+max(0,1-nh*nh);
    return a2/(PI_H*len*len);
}
float3 spec_response(Patch s,float3 d,out float pdf){
    pdf=0;
    float nv=dot(s.m.n,s.v);
    float nl=dot(s.m.n,d);
    if(nv<=0||nl<=0||s.m.rough<=0)return 0;
    float3 h=unit_h(s.v+d,s.m.n);
    float nh=saturate(dot(h,s.m.n));
    float a=max(.001,s.m.rough*s.m.rough);
    float a2=a*a;
    // H73, Heitz. The directional PDF and the light response share the
    // visible-normal distribution; the response also includes G1(d).
    float ndf=ggx_ndf_h(nh,a2);
    float g_view=smith_exit_h(nv,a2);
    pdf=ndf*g_view/(4*nv);
    float kernel=ndf*smith_exit_h(nl,a2)*g_view/(4*nv);
    return mirror_tint(s.m,dot(h,s.v))*kernel;
}
