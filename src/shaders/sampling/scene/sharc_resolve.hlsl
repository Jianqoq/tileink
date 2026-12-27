// Moving cameras read a stable history plane. Stage the resolved result
// in the consumed sum plane, then publish it after the dispatch barrier.
// A static view needs only one pass.
#if TI_RC_MOVING
ByteAddressBuffer eyes:register(t1);
float4 ti_rc_adjacent(uint2 key){
    int3 c=int3(key.x,((key.x>>17)&16383u)|(key.y<<14),key.y>>3);
    c=(c<<15)>>15;
    uint level=(key.y>>20)&255u;
    float3 center=(float3(c)+0.5f)*ti_rc_side(level);
    float3 now=asfloat(eyes.Load3(0))-center;
    float3 old=asfloat(eyes.Load3(16))-center;
    bool closer=dot(now,now)<dot(old,old);
    if((!closer && level==1u)||(closer && level==120u))return 0;
    int3 adjacent=closer?(c>>1):(c*2);
    uint2 other=ti_rc_key(adjacent,closer?level+1u:level-1u,(key.y>>28)&7u);
    uint slot=ti_rc_find(other);
    if(slot==~0u)return 0;
    return ti_rc_unpack(frame_grid.Load2(ti_rc_history(slot)));
}
#endif

void ti_rc_publish(uint id,uint4 resolved){
    if(!resolved.z)frame_grid.Store2(TI_SHARC_BASE+id*8u,0u);
    frame_grid.Store4(ti_rc_history(id),resolved);
    frame_grid.Store4(ti_rc_sum(id),0u);
}

// The update dispatch finished all reductions before resolve. Only this
// invocation writes the meter. A second (moving view) publish leaves it alone.
void ti_rc_resolve_meter(){
    uint4 m=frame_grid.Load4(ti_rc_meter());
    float limit=asfloat(m.x);
    if(m.z!=0u && m.w==0u){
        float gray=exp2(float(m.y)/(64.0f*float(m.z))-40.0f);
        // RTXPT's update filter uses a strength of 0.5 relative to
        // pre-exposed middle gray. Here gray is in scene-linear units.
        float next=gray*(500.0f*rsqrt(0.18f));
        limit=limit>0.0f?lerp(limit,next,0.25f):next;
    }
    frame_grid.Store4(ti_rc_meter(),uint4(asuint(limit),0u,0u,0u));
}

[numthreads(8,8,1)]
void sharc_resolve(uint2 p:SV_DispatchThreadID){
    uint id=p.y*TI_SHARC_WIDTH+p.x;
    if(p.x>=TI_SHARC_WIDTH || id>=TI_SHARC_SLOTS)return;
    if(id==TI_SHARC_SLOTS-1u){
#if !TI_RC_PUBLISH
        ti_rc_resolve_meter();
#endif
        return;
    }
    uint2 key=frame_grid.Load2(TI_SHARC_BASE+id*8u);
    if(!key.x)return;
    uint4 totals=frame_grid.Load4(ti_rc_sum(id));
#if TI_RC_PUBLISH
    ti_rc_publish(id,totals);
#else
    uint4 previous=frame_grid.Load4(ti_rc_history(id));
    uint frames=(previous.z&65535u)+1u;
    uint idle=totals.w==0u?(previous.z>>16)+1u:0u;
    uint4 next=0;
    // Idle and active age are in frames. Confidence is a separate sample
    // weight. Mark overflow as an invalid entry rather than wrapping HDR.
    if(idle<TI_RC_IDLE && (totals.w&0x80000000u)==0u){
        if(!totals.w){
            next=uint4(previous.xy,frames|(idle<<16),0u);
        }else{
            float4 prior=ti_rc_unpack(previous.xy);
            float weight=prior.w*min(1.0f,float(TI_RC_ACCUMULATION)/float(frames));
            float3 sum=float3(totals.xyz)/65536.0f+weight*prior.xyz;
            weight+=float(totals.w);
#if TI_RC_MOVING
            if(frames<=2u){
                float4 other=ti_rc_adjacent(key);
                sum+=other.xyz*other.w;
                weight+=other.w;
            }
#endif
            next=uint4(ti_rc_pack(float4(sum/weight,weight)),min(frames,TI_RC_ACCUMULATION),0u);
        }
    }
#if TI_RC_MOVING
    frame_grid.Store4(ti_rc_sum(id),next);
#else
    ti_rc_publish(id,next);
#endif
#endif
}
