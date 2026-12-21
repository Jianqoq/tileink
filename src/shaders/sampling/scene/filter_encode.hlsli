// Identical conversions for the separate preparation pass and the
// single-sample lighting writer. Only typed SDK stores round to FP16.
#if TI_DISTANT_PATH && TI_ORDERED_MATH && !defined(__spirv__)
// Keep the pre-existing visibility and SDK input arithmetic independent
// of the ordered BSDF math used by the surrounding transport kernel.
#undef dot
#undef normalize
float4 ti_filter_project(float4 v){
    return float4(dot(asfloat(TI_RAW(7)),v),dot(asfloat(TI_RAW(8)),v),
                  dot(asfloat(TI_RAW(9)),v),dot(asfloat(TI_RAW(10)),v));
}
float3 ti_filter_camera(float2 pixel,out float3 origin,out float far_t){
    float2 clip=(pixel/settings.region.xy-0.5f)*float2(2,-2);
    float z=TI_RAW(0).y!=0u?1:0;
    float4 start=ti_filter_project(float4(clip,z,1-z));
    float4 end=ti_filter_project(float4(clip,1-z,z));
    origin=start.xyz/start.w;
    float3 d=end.w==0?end.xyz:end.xyz/end.w-origin;
    float len=length(d);
    far_t=end.w==0?3.402823e38f:len;
    return d/len;
}
#endif
float ti_filter_z(float4 view_z,float4 position){
    return position.w>0?min(65504,abs(dot(view_z,position))):65504;
}
float2 ti_filter_flow(float2 v,float2 jitter,uint2 size){
    return clamp((v+jitter)/float2(size),-2,2);
}
float3 ti_filter_unit(float3 n){
    return dot(n,n)>0?normalize(n):float3(0,0,1);
}
#if TI_DISTANT_PATH && TI_ORDERED_MATH && !defined(__spirv__)
#define dot ti_rg_dot
#define normalize ti_rg_unit
#endif
float4 ti_filter_normal(float3 n,float roughness){
    float3 q=n/dot(abs(n),1.0f.xxx);
    float r=max(roughness,1.5f/512)*(n.z<0?-1:1);
    return float4(float3(q.x+q.y,q.y-q.x,r)*0.5f+0.5f,0);
}
float4 pack_signal(float4 value,float z,float rough){
    float3 c=clamp(value.rgb,0,65504);
#if RELAX
    return float4(c,clamp(value.w,0,65504));
#else
    float y=dot(c,float3(0.25f,0.5f,0.25f));
    float weight=(1-exp2(-200*rough*rough))*sqrt(rough);
    float range=(3+0.1f*z)*(20-19*weight);
    float hit=value.w<=0?1:clamp(value.w/range,0.0001f,1);
    return float4(y,0.5f*(c.r-c.b),c.g-y,hit);
#endif
}
