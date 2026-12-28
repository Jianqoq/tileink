// Clip depth is [0,1]. A point at infinity is already a direction.
float4 ti_project(uint offset,float4 v){
    return float4(dot(TI_F4(TI_RAW(offset)),v),dot(TI_F4(TI_RAW(offset+1u)),v),
                  dot(TI_F4(TI_RAW(offset+2u)),v),dot(TI_F4(TI_RAW(offset+3u)),v));
}
void ti_primary(uint2 p){
    float2 size=float2(settings.region.xy);
    float2 center=float2(p)+0.5f;
    float2 clip=(center/size-0.5f)*float2(2,-2);
    uint4 camera=TI_RAW(8u);
    float near_z=camera.z!=0u?1.0f:0.0f;
    // Select the precomposed depth-one or depth-zero column.
    float4 start=ti_project(0u,float4(clip,near_z,1.0f-near_z));
    float4 end=ti_project(0u,float4(clip,1.0f-near_z,near_z));
    float3 a=start.xyz/start.w;
    float3 v=end.w==0?end.xyz:end.xyz/end.w-a;
    float len=length(v);
    float far_t=end.w==0?3.402823e38f:len;
    TiHit hit=(TiHit)0;
    bool found=false;
    if(len>0.0f && isfinite(len) && all(isfinite(a)) && camera.y!=0u){
#ifdef TI_RASTER_VISIBILITY
        found=ti_raster_hit(p,a,v/len,far_t,hit);
#else
        found=ti_closest(a,v/len,0.0f,far_t,camera.y,hit);
#endif
    }
#if !TI_SURFACE_HITS
    float2 velocity=float2(1e8f,1e8f);
#ifdef TI_PRIOR_POSE
    if(found)velocity=ti_motion(p,hit);
#else
#if HY_SOFTWARE
    bool valid=false;
    float3 before=0;
    if(found)before=hy_prior(hit,valid);
    float4 prev=ti_project(4u,float4(before,1));
    bool moved=!valid;
#else
    float4 prev=ti_project(4u,float4(hit.position,1));
    uint change=camera.x;
    bool moved=false;
    if(found && change!=0u){
        if(camera.w!=0u){
            uint slot=uint(ti_table(objects,1u+hit.obj*5u).x);
            moved=TI_RAW(camera.w+slot/4u)[slot%4u]!=0u;
        }else moved=asuint(ti_table(objects,5u+hit.obj*5u).x)==change;
    }
#endif
    if(found&&!moved&&prev.w>0.0f&&prev.z>=0.0f&&prev.z<=prev.w)
        velocity=(prev.xy/prev.w*float2(0.5f,-0.5f)+0.5f)*size-center;
#endif
#endif
    uint2 step_y=uint2(0,settings.region.y);
    TI_STORE(p,float4(hit.normal,hit.t));
    TI_STORE(p+step_y,float4(hit.obj,hit.prim,hit.uv));
#if !TI_SURFACE_HITS
    TI_STORE(p+2u*step_y,velocity.xyxy);
#endif
    TI_STORE(p+TI_POSITION_PLANE*step_y,float4(hit.position,found?1:0));
}
