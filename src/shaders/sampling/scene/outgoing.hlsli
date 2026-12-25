#if TI_HIT_QUEUE
// Both passes use the same record. One slot belongs to one path in one
// tile. Bytes 0..11 contain the pixel and padding. Bytes 12..143 hold
// conditional state. Bytes 144..223 carry the five payload vectors once.
// After dequeue the vectors travel as shader arguments, not through VRAM.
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
    float3 radiance,float3 origin,TiSignals signals){
    // The footprint direction changes on scatter. Project it onto
    // the receiving tangent plane only once the intersection is known.
    [loop]for(uint j=0u;j<media.depth;j++){
        path_state.Store2(addr+j*8u,uint2(media.ids[j],asuint(media.indices[j])));
    }
    if(x.delta!=0u){
        TiHit future=(TiHit)0;
        future.t=-1;
        frame=ti_scattered_frame(frame,view,l,dn,x,future);
        path_state.Store3(addr+64u,asuint(frame.dx));
        path_state.Store3(addr+76u,asuint(frame.dy));
        path_state.Store3(addr+88u,asuint(frame.vx));
        path_state.Store3(addr+100u,asuint(frame.vy));
    }
    if(face.x!=~0u){
        path_state.Store2(addr+112u,face);
        path_state.Store3(addr+120u,asuint(departure));
    }
    cone.y=min(2.0f,cone.y*eta+x.spread);
    uint flags=(bounce+1u)|(media.depth<<8u)|(x.delta!=0u?ti_delta:0u)|(face.x!=~0u?ti_contact:0u);
    path.words[0]=asuint(float4(beta,x.pdf));
    path.words[1]=uint4(asuint(radiance),flags);
    path.words[2]=uint4(asuint(origin),ti_at_list|ti_at_slots);
    path.words[3]=uint4(asuint(x.dir),asuint(ti_at_length));
    path.words[4]=uint4(asuint(cone),signals.rr_branch,asuint(signals.rr_t));
}
#endif
