// Screen derivatives of hit position and incoming direction. A zero frame
// denotes a non-specular scattering event; use its widening cone instead.
struct TiFootprint {
    float3 dx,dy,vx,vy;
#if HY_REAR_TRANSMISSION && TI_POINT_COLOR
    float3 receiverRay,receiverOriginDelta;
    float4 receiverUv;
#endif
};
float4 ti_unproject(float4 v){
    return float4(dot(asfloat(TI_RAW(7)),v),dot(asfloat(TI_RAW(8)),v),
                  dot(asfloat(TI_RAW(9)),v),dot(asfloat(TI_RAW(10)),v));
}
float3 ti_on_plane(float3 delta,float3 ray,float3 n){
    float c=dot(ray,n);
    return abs(c)>1e-6f?delta-ray*(dot(n,delta)/c):0;
}
// A window narrows only the dispatch. The projection and the world-space
// footprint of one pixel still belong to the full camera sensor.
uint2 ti_camera_extent(){
#if TI_REFERENCE_WINDOW
    return TI_RAW(13).zw;
#else
    return settings.region.xy;
#endif
}
TiFootprint ti_camera_frame(float3 pos,float3 view,float3 normal){
    TiFootprint f=(TiFootprint)0;
    float scale=dot(asfloat(TI_RAW(11)),float4(pos,1));
    uint2 film=ti_camera_extent();
    float4 x=ti_unproject(float4(2.0f/film.x,0,0,0))*scale;
    float4 y=ti_unproject(float4(0,-2.0f/film.y,0,0))*scale;
    float3 dx=x.xyz-pos*x.w,dy=y.xyz-pos*y.w;
    f.dx=ti_on_plane(dx,view,normal);
    f.dy=ti_on_plane(dy,view,normal);
    float4 eye=asfloat(TI_RAW(2));
    if(eye.w!=0){
        float inv=rcp(max(1e-8f,length(pos-eye.xyz)));
        f.vx=(dx-view*dot(view,dx))*inv;
        f.vy=(dy-view*dot(view,dy))*inv;
    }
    return f;
}
void ti_propagate_axis(inout float3 dp,inout float3 dv,float3 incoming,float3 n,float3 dn,
                       float3 d,float eta,bool transmit,TiHit target){
    float c=dot(incoming,n);
    float dc=dot(dv,n)+dot(incoming,dn);
    if(!transmit)dv-=2*(dc*n+c*dn);
    else if(eta!=1){
        float t=dot(d,n);
        if(abs(t)<1e-5f){dv=0;dp=0;return;}
        dv=eta*dv+(eta*eta*c/t-eta)*dc*n+(t-eta*c)*dn;
    }
#if !TI_HIT_DRIVEN
#if TI_HIT_QUEUE
    if(target.t>=0)
#endif
    dp=ti_on_plane(dp+target.t*dv,d,target.normal);
#endif
}
TiFootprint ti_propagate(TiFootprint f,float3 view,float3 n,float3 dn[2],float3 dir,float eta,
                         bool transmit,bool smooth_event,TiHit target){
    if(!smooth_event)return (TiFootprint)0;
    ti_propagate_axis(f.dx,f.vx,-view,n,dn[0],dir,eta,transmit,target);
    ti_propagate_axis(f.dy,f.vy,-view,n,dn[1],dir,eta,transmit,target);
    return f;
}
