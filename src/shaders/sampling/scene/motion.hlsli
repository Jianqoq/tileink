// The current hit and barycentrics are still in registers. Do not read
// back the output atlas or replace velocity in a second image-wide pass.
#if !TI_INTEGRATE || TI_RTXPT || TI_NEE_FEEDBACK || HY_SHEET_GUIDES || REFRACTION_PSR
#define TI_PRIOR_POSE 1
float4 prior(uint i){
    return prior_pose.Load(int3(i&4095u,i>>12u,0));
}
float3 ti_object_local(TiHit hit,uint table,out uint motion_object){
    uint obj=hit.obj,prim=hit.prim;
    float4 info=asfloat(objects.Load4(16+80*obj));
    uint slot=uint(info.x);
    // Additional pages and compound BLAS members share a transform.
    motion_object=info.z<0 ? uint(-info.z)-1u : obj;
    uint3 ids=mesh_buffers[NonUniformResourceIndex(3*slot+1)].Load3(12*prim);
    float3 weights=float3(1-hit.uv.x-hit.uv.y,hit.uv);
    uint4 range=TI_RAW(table+slot);
    uint offset=range.x;
    // Regrouped or streamed instances use the previous frame's row order.
    [branch] if(range.w!=0u){
        uint base=table+range.w;
        uint2 prefix=TI_RAW(base).xy;
        offset=offset-prefix.x+prefix.y;
        // Packed scalar indices follow one uint4 header. Avoid spilling a
        // temporary uint4 just to select one dynamic component.
        motion_object=TI_RAW_WORD(base+1u,obj);
        // A streamed-in object has no pose in the old table. Do not project
        // an unrelated object which happened to occupy the new hit slot.
        if(motion_object==~0u)return hit.position;
    }
    float3 x=0;
    [unroll] for(uint k=0;k<3;k++){
        float3 vertex;
        if(info.w<0)vertex=prior(offset+ids[k]).xyz;
        else vertex=asfloat(mesh_buffers[NonUniformResourceIndex(3*slot)].Load3(uint(info.w)*ids[k]));
        x+=vertex*weights[k];
    }
    return x;
}
float3x4 ti_old_model(uint obj){
    return float3x4(prior(3*obj),prior(3*obj+1),prior(3*obj+2));
}
#if !TI_INTEGRATE || TI_NEE_FEEDBACK
float2 ti_surface_motion(uint2 p,TiHit hit,out float3 world){
    world=hit.position;
#if TI_INTEGRATE
    uint table=TI_RAW(12).z;
    float4x4 vp=float4x4(asfloat(TI_RAW(13)),asfloat(TI_RAW(14)),asfloat(TI_RAW(15)),asfloat(TI_RAW(16)));
    if(TI_RAW(12).y==0){
        float4 v=float4(hit.position,1);
        float4 prev=float4(dot(vp[0],v),dot(vp[1],v),dot(vp[2],v),dot(vp[3],v));
        if(prev.w>0 && prev.z>=0 && prev.z<=prev.w)
            return (prev.xy/prev.w*float2(0.5f,-0.5f)+0.5f)*settings.region.xy-(float2(p)+0.5f);
        return 1e8f;
    }
#else
    uint table=10u;
    float4x4 vp=float4x4(asfloat(TI_RAW(4)),asfloat(TI_RAW(5)),asfloat(TI_RAW(6)),asfloat(TI_RAW(7)));
#endif
    uint motion_object;
    float3 x=ti_object_local(hit,table,motion_object);
    if(motion_object==~0u)return 1e8f;
    float3x4 model=ti_old_model(motion_object);
    world=mul(model,float4(x,1));
    // Cancel the previous camera and object translations before adding
    // the local offset. This preserves subpixel motion far from the origin.
    precise float4 clip=mul(vp,float4(model._m03_m13_m23,1))+mul(vp,float4(mul((float3x3)model,x),0));
    float2 velocity=float2(1e8f,1e8f);
    if(clip.w>0 && clip.z>=0 && clip.z<=clip.w)
        velocity=(clip.xy/clip.w*float2(0.5f,-0.5f)+0.5f)*settings.region.xy-(float2(p)+0.5f);
    return velocity;
}
float2 ti_motion(uint2 p,TiHit hit){
    float3 unused;
    return ti_surface_motion(p,hit,unused);
}
#endif
#endif
