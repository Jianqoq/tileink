bool hy_closest(float3 pos,float3 d,uint2 id,float3 geom,out TiHit h) {
    if(!ti_trace_from(pos,d,0,HY_INF,8u,id,~0u,h,geom))return false;
#if !TI_RESOLVE_AT_MATERIAL
    ti_resolve_geometry(h,d,true);
#endif
    return true;
}

// Visible GGX normals after Heitz (S3 in docs/native/research-credits.md).
float3 hy_micro(HySurface m,float3 v,float2 xi) {
    if(hy_delta(m))return m.n;
    float3 t=hy_axis(m.n),b=cross(m.n,t);
    float s,c;sincos(2*HY_PI*xi.y,s,c);
    float3 h=ti_visible_normal(float3(dot(v,t),dot(v,b),max(1e-6f,dot(v,m.n))),
                               (m.rough*m.rough).xx,sqrt(xi.x)*float2(c,s));
    return hy_unit(t*h.x+b*h.y+m.n*h.z,m.n);
}

// A balance mixture of cosine and visible GGX directions. The probe
// and a resumed optical path use the same pixel and seed.
float3 hy_joint_direction(uint2 p,HySurface m,float3 eye,float2 u) {
    uint coin=hy_seed(p,0xcfd58b61u);
    if(hy_joint_filtered(m) && hy_next(coin)<2.f/3.f)return reflect(-eye,hy_micro(m,eye,u.yx));
    return hy_cone(m.n,sqrt(1-u.y),u.x);
}
