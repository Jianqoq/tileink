#if TI_HIT_DRIVEN
// Iterative traversal. Only committed triangles invoke a group. A miss
// evaluates the sky with the previous event's exact distribution.
float3 ti_reference(uint2 p,uint index,out bool valid,out TiSignals signals,out bool pending,uint local_address){
    valid=true;
    pending=false;
    signals=(TiSignals)0;
    TiRayState path;
    uint addr=ti_side_address(local_address);
    [unroll]for(uint i=0;i<5u;i++)path.words[i]=path_state.Load4(ti_payload_address(local_address,i));
    [loop]while((path.words[1].w&ti_end)==0u){
        uint state=path.words[1].w;
        uint depth=(state>>8u)&15u;
        uint bounce=state&255u;
#if TI_OPEN_HIT
        const uint enclosing=~0u;
#else
        uint enclosing=depth==0u?~0u:path_state.Load(addr+ti_media_top(depth)*4u);
#endif
        float3 d=asfloat(path.words[3].xyz);
        float3 o=asfloat(path.words[2].xyz);
        float3 departure=0;
        uint2 source=uint2(~0u,~0u);
        if((state&ti_contact)!=0u){
            source=path_state.Load2(addr+ti_contact_offset);
            departure=asfloat(path_state.Load3(addr+ti_contact_offset+8u));
        }
        RayDesc ray;
        ray.Origin=o;ray.Direction=d;ray.TMin=0;ray.TMax=3.402823466e38f;
        const bool any_blocker=false;
#ifdef TI_SECONDARY_MASK
        const uint mask=TI_SECONDARY_MASK;
#else
        const uint mask=255u;
#endif
        TI_RAY_QUERY(TI_PRIMITIVE_FLAGS) q;
        ti_query_segment(q,ray,mask,source,enclosing,departure,any_blocker);
#ifdef TI_POINT_REFLECTION
        [branch] if((state&ti_reflected)!=0u && (TI_POINT_REFLECTION)){
            float endT=ray.TMax;
            if(q.CommittedStatus()==COMMITTED_TRIANGLE_HIT)endT=q.CommittedRayT();
            float3 weight=asfloat(path.words[0].xyz),sum=asfloat(path.words[1].xyz);
            ti_program_reflection((state>>16u)&255u,o,d,endT,weight,sum);
            path.words[0].xyz=asuint(weight);
            path.words[1].xyz=asuint(sum);
        }
#endif
        if(q.CommittedStatus()!=COMMITTED_TRIANGLE_HIT){
            float3 beta=asfloat(path.words[0].xyz);
            float3 radiance=asfloat(path.words[1].xyz);
#if TI_POINT_PROGRAM
            ti_program_segment((state>>16u)&255u,false,o,d,3.402823466e38f,p,0,beta,radiance);
#endif
            if(TI_RAW(0).x!=0u){
                ti_at_list=path.words[2].w&~3u;
                ti_at_slots=path.words[2].w&3u;
                beta*=ti_beer(ti_volume(ti_read_stack(addr,depth)),3.402823466e38f,false);
                float3 axis=0;
#if TI_OPEN_HIT
                axis=asfloat(path_state.Load3(addr+20u));
#endif
                radiance+=ti_sky_miss(beta,d,(state&ti_delta)!=0u,asfloat(path.words[0].w),0,axis,p,2u*bounce+1u);
            }
            return radiance;
        }
        uint terminal=uint(bounce>settings.features.y);
#ifdef __spirv__
        // The backend binds this call to the existing committed query.
        TraceRay(scene_as,0u,q.CommittedInstanceIndex(),0u,terminal,1u,ray,path);
#else
        dx::HitObject object=dx::HitObject::FromRayQuery(q);
        object.SetShaderTableIndex(0u);
        TI_INVOKE_REORDER(object,terminal);
        dx::HitObject::Invoke(object,path);
#endif
    }
    valid=(path.words[1].w&ti_invalid)==0u;
    return asfloat(path.words[1].xyz);
}
#endif
