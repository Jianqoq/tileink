// Reconstruct near/far points from finite [0,1] clip depth, including orthographic views.
float4 ti_project(uint offset,float4 v){
    return float4(dot(TI_F4(TI_RAW(offset)),v),dot(TI_F4(TI_RAW(offset+1u)),v),
                  dot(TI_F4(TI_RAW(offset+2u)),v),dot(TI_F4(TI_RAW(offset+3u)),v));
}
float3 ti_endpoint(float2 clip,float z){
    float4 h=ti_project(0u,float4(clip,z,1));
    return h.xyz/h.w;
}
void ti_primary(uint2 p){
    float2 size=float2(settings.region.xy);
    float2 center=float2(p)+0.5f;
    float2 clip=(center/size-0.5f)*float2(2,-2);
    float3 a=ti_endpoint(clip,0.0f),v=ti_endpoint(clip,1.0f)-a;
    float far_t=length(v);
    TiHit hit=(TiHit)0;
    bool found=false;
    if(far_t>0.0f&&isfinite(far_t))found=ti_closest(a,v/far_t,0.0f,far_t,255u,hit);
    float4 prev=ti_project(4u,float4(hit.position,1));
    float2 velocity=float2(1e8f,1e8f);
    uint change=TI_RAW(8u).x;
    bool moved=change!=0u&&asuint(ti_table(objects,5u+hit.obj*5u).x)==change;
    if(found&&!moved&&prev.w>0.0f&&prev.z>=0.0f&&prev.z<=prev.w)
        velocity=(prev.xy/prev.w*float2(0.5f,-0.5f)+0.5f)*size-center;
    uint2 step_y=uint2(0,settings.region.y);
    TI_STORE(p,float4(hit.normal,hit.t));
    TI_STORE(p+step_y,float4(hit.obj,hit.prim,hit.uv));
    TI_STORE(p+2u*step_y,velocity.xyxy);
    TI_STORE(p+3u*step_y,float4(hit.position,found?1:0));
}
