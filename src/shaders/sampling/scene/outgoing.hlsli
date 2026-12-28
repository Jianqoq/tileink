#if TI_HIT_QUEUE
// Each tile starts with groups of 64 IDs and five payload planes (84 B
// per path). Side records follow all groups in the tile. Store only IDs
// for the eight nested media, then 48 B of derivatives and 20 B of contact.
// The 64 IDs start at a 256-byte boundary. SER changes lane membership,
// so addresses are always derived from the original dispatch slot.
uint ti_payload_address(uint slot,uint plane){
    return (slot&~255u)+64u*4u+(slot&255u)*4u+plane*(64u*16u);
}
uint ti_side_address(uint slot){
    const uint count=TI_LOCAL_SIDE*TI_LOCAL_SIDE;
    const uint bytes=TI_HIT_STRIDE*count;
    uint tile=(slot/bytes)*bytes;
    uint rank=(slot-tile)/(84u*64u)*64u+((slot&255u)/4u);
    return tile+84u*count+rank*(TI_HIT_STRIDE-84u);
}
#if TI_OPEN_HIT
static const uint ti_contact_offset=0u;
#else
static const uint ti_contact_offset=80u;
#endif
#if defined(__spirv__) || !TI_HIT_DRIVEN
struct TiRayState { uint4 words[5]; };
#else
struct [raypayload] TiRayState {
    uint4 words[5] : read(caller,closesthit) : write(caller,closesthit);
};
#endif
// Throughput and scattering PDF, radiance and control, ray and feedback,
// cone footprint and reflection guide. Preserve all floating point bits.
// Only nested media, delta differentials and contact tests use side storage.
static const uint ti_end=1u<<31;
static const uint ti_invalid=1u<<30;
static const uint ti_delta=1u<<12;
static const uint ti_contact=1u<<13;

void ti_pack_ray(out TiRayState path,uint addr,uint bounce,TiMedia media,
    TiScatter x,TiFootprint frame,float3 view,TiLobes l,float3 dn[2],
    uint2 face,float3 departure,float2 cone,float eta,float3 beta,
    float3 radiance,float3 origin,TiSignals signals,TiHit receiver){
#if TI_OPEN_HIT
    // A non-patch sky uses the exact previous receiver axis in its MIS PDF.
    // There is no closed medium or mip footprint on this path.
    path_state.Store3(addr+20u,asuint(ti_proposal_axis(receiver,false)));
#else
    // The footprint direction changes on scatter. Project it onto
    // the receiving tangent plane only once the intersection is known.
    // Keep the slot stride used by hit_dispatch. The queued path recovers
    // the IOR from the same instance row as the camera guide.
    [loop]for(uint j=0u;j<media.depth;j++)
        path_state.Store(addr+j*4u,media.ids[j]);
    if(x.delta!=0u){
        TiHit future=(TiHit)0;
        future.t=-1;
        frame=ti_scattered_frame(frame,view,l,dn,x,future);
        path_state.Store3(addr+32u,asuint(frame.dx));
        path_state.Store3(addr+44u,asuint(frame.dy));
        path_state.Store3(addr+56u,asuint(frame.vx));
        path_state.Store3(addr+68u,asuint(frame.vy));
    }
#endif
    if(face.x!=~0u){
        path_state.Store2(addr+ti_contact_offset,face);
        path_state.Store3(addr+ti_contact_offset+8u,asuint(departure));
    }
    cone.y=min(2.0f,cone.y*eta+x.spread);
    uint flags=(bounce+1u)|(media.depth<<8u)|(x.delta!=0u?ti_delta:0u)|(face.x!=~0u?ti_contact:0u);
#if TI_POINT_PROGRAM
    flags|=(media.region&255u)<<16u;
#ifdef TI_POINT_REFLECTION
    flags|=media.image;
#endif
#endif
    path.words[0]=asuint(float4(beta,x.pdf));
    path.words[1]=uint4(asuint(radiance),flags);
    path.words[2]=uint4(asuint(origin),ti_at_list|ti_at_slots);
    path.words[3]=uint4(asuint(x.dir),asuint(ti_at_length));
    path.words[4]=uint4(asuint(cone),signals.rr_branch,asuint(signals.rr_t));
}
#endif
