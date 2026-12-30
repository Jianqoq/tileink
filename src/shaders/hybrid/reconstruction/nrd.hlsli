
// [H7] Tileink's packing for the NRD 4.18 ABI configured in build/nrd.
// R10G10B10A2: rotated L1 disk, signed linear roughness, 2-bit class.
// The guide textures can be reused after each independent NRD dispatch.
static const float HALF_H=65504.;
#define NRD_H asfloat(TI_RAW(37))
#if HAVE_SIGNAL_OUT
float4 normal_signal(SurfaceH m){
    float3 n=m.depth>0?m.n:float3(0,0,1);
    float2 xy=n.xy/dot(1,abs(n));
    float2 uv=float2(dot(xy,1),xy.y-xy.x);
    float radius=max(m.rough,3./1024.);
    uint class_id=m.glass>0?2u:m.metal>0?1u:(m.flags&SURFACE_FLAT)!=0?3u:0u;
    return float4(.5+.5*float3(uv,(n.z<0?-radius:radius)),float(class_id)/3.);
}
void guides_h(uint2 p,SurfaceH m,float2 flow,uint material_class=4u){
    hy_motion_out[p]=float4(clamp(flow,-HALF_H,HALF_H),0,0);
    hy_depth_out[p]=float4(m.depth>0?min(m.depth,HALF_H):HALF_H,0,0,0);
    float4 packed=normal_signal(m);
    if(material_class<4u)packed.w=float(material_class)/3.;
    hy_normal_out[p]=packed;
}
void guides_h(uint2 p,SurfaceH m){
    guides_h(p,m,motion_h(p)/float2(SIZE));
}
// H33. NRD REBLUR uses YCoCg radiance and normalized hit distance.
float4 reblur_signal(float3 rgb,float distance,float depth,float roughness){
    float slope=sqrt(roughness)*(1-exp2(-200*roughness*roughness));
    float unit=(NRD_H.y+depth*NRD_H.z)*lerp(NRD_H.w,1,slope);
    float3 c=min(sane(rgb),HALF_H);
    float y=dot(float3(.25,.5,.25),c);
    return float4(y,.5*(c.r-c.b),c.g-y,saturate(distance/max(1.e-8,unit)));
}
#endif
float3 unpack_reblur(float4 filtered){
    float3 co=float3(filtered.y,-filtered.y,filtered.z);
    return sane(filtered.x+float3(co.x-co.z,co.z,co.y-co.z));
}
bool in_nrd_range(SurfaceH m){
    return m.depth>0 && m.depth<min(NRD_H.x,HALF_H);
}
