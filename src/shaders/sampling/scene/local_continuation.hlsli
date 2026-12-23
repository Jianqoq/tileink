#if TI_LOCAL
// In the sky-only surface kernel, the producer runs faster with
// the general sample loop. Without roulette, more paths survive the second
// hit, so defer compaction by one hit. Both passes must agree on the cut.
#if (defined(__spirv__) || TI_DENSE_LOCAL) && TI_SURFACE_ONLY && TI_STANDARD && TI_NO_MAPS && TI_SKY_ONLY && TI_AREA_ONLY
#define TI_LOCAL_LOOP (!TI_LOCAL_RESUME)
#if !TI_ROULETTE
#define TI_LOCAL_SPLIT 2u
#endif
#else
#define TI_LOCAL_LOOP 0
#if TI_DENSE_LOCAL && (TI_SURFACE_ONLY || TI_SINGLE_SOLID)
// Keep coherent short paths together for one more hit. A nested stack
// instead benefits from the earlier cut at lower live-state pressure.
#define TI_LOCAL_SPLIT 2u
#endif
#endif
// DXIL benefits from a single primary event before compaction. The
// SPIR-V producer keeps the first indirect event with the primary.
#if TI_LOCAL_GUIDES && (!defined(__spirv__) || TI_CACHE_QUEUE)
#define TI_PRIMARY_QUEUE 1
#define TI_LOCAL_SPLIT 0u
#endif
#ifndef TI_LOCAL_SPLIT
#define TI_LOCAL_SPLIT 1u
#endif
// One counter per screen region. State storage is reused by successive
// horizontal bands. Both dispatches address the same original pixel.
uint ti_local_tile(uint2 p){
    return p.x/TI_LOCAL_SIDE+(p.y/TI_LOCAL_SIDE)*((settings.region.x+TI_LOCAL_SIDE-1u)/TI_LOCAL_SIDE);
}
#define TI_LOCAL_FILTER (TI_LOCAL_CONE && TI_FILM_SINGLE)
#define TI_LOCAL_SHORT (TI_LOCAL_FIXED && !TI_LOCAL_FILTER)
// Each 8x8 group reads one contiguous plane per field. The shortest
// color record uses three uint4 planes and one scalar. Filtered
// records use five to seven uint4 planes. Keep in sync with local_stride.
#if TI_LOCAL_CONE
#define TI_LOCAL_STEP (64u*16u)
#else
#define TI_LOCAL_STEP 16u
#endif
// The short layout uses a slot index to address two different plane
// widths. The other layouts use a byte offset throughout.
uint ti_local_slot(uint tile,uint rank){
#if TI_LOCAL_SHORT
    return (tile-asuint(settings.gates.w))*TI_LOCAL_SIDE*TI_LOCAL_SIDE+rank;
#elif TI_LOCAL_FILTER
    uint first=(tile-asuint(settings.gates.w))*TI_LOCAL_SIDE*TI_LOCAL_SIDE+(rank&~63u);
    return first*TI_RAW(3).w+(rank&63u)*16u;
#elif TI_LOCAL_CONE
    uint first=(tile-asuint(settings.gates.w))*TI_LOCAL_SIDE*TI_LOCAL_SIDE+(rank&~63u);
    return first*64u+(rank&63u)*16u;
#else
    return ((tile-asuint(settings.gates.w))*TI_LOCAL_SIDE*TI_LOCAL_SIDE+rank)*TI_RAW(3).w;
#endif
}
uint ti_local_header(uint slot){
#if TI_TILE_RECORD && !TI_CACHE_QUEUE
    return (slot&~63u)*52u+(slot&63u)*16u;
#elif TI_LOCAL_SHORT
    return (slot&~63u)*56u+(slot&63u)*16u;
#else
    return slot;
#endif
}
#if TI_LOCAL_SHORT || TI_PRIMARY_QUEUE
uint ti_local_tail(uint slot){
#if TI_PRIMARY_QUEUE
    return slot+3u*TI_LOCAL_STEP;
#elif TI_TILE_RECORD
    return (slot&~63u)*52u+3u*TI_LOCAL_STEP+(slot&63u)*4u;
#else
    return (slot&~63u)*56u+3u*TI_LOCAL_STEP+(slot&63u)*8u;
#endif
}
#endif
#if TI_LOCAL_RESUME
#if TI_PRIMARY_QUEUE
void ti_finish_guides(uint slot,inout TiSignals g,out float3 primary,out float3 fraction){
    float4 matte=asfloat(path_state.Load4(slot+4u*TI_LOCAL_STEP));
    g.diffuse=matte.xyz;
    g.distance=matte.w;
    g.emission=0;
#if TI_CACHE_QUEUE
    // At this cut primary radiance equals the queued running sum.
    // Recover it after tracing so it need not stay live in the loop.
    float4 end=asfloat(path_state.Load4(ti_local_tail(slot)));
    primary=float3(asfloat(path_state.Load2(slot+2u*TI_LOCAL_STEP+8u)),end.x);
    fraction=end.yzw;
#else
    float4 front=asfloat(path_state.Load4(slot+5u*TI_LOCAL_STEP));
    primary=front.xyz;
    fraction=float3(asfloat(path_state.Load2(ti_local_tail(slot)+8)),front.w);
#endif
}
#endif
bool ti_local_pop(inout uint2 p,uint lane,out uint address){
    address=0;
    // Padding groups on the final band can fall entirely outside the image.
    if(any(p/TI_LOCAL_SIDE*TI_LOCAL_SIDE>=settings.region.xy))return false;
    uint tile=ti_local_tile(p);
    uint2 group=(p%TI_LOCAL_SIDE)/8u;
    uint rank=(group.y*(TI_LOCAL_SIDE/8u)+group.x)*64u+lane;
    if(rank>=local_counts.Load(tile*4))return false;
    address=ti_local_slot(tile,rank);
    uint id=path_state.Load(ti_local_header(address));
#if TI_TILE_RECORD
    // Producers and consumers share the region, including partial bands.
    p=p/TI_LOCAL_SIDE*TI_LOCAL_SIDE+uint2(id&63u,(id>>6)&63u);
#else
    p=uint2(id%settings.region.x,id/settings.region.x);
#endif
    return true;
}
void ti_local_load(uint slot,out TiHit hit,out float3 view,out float3 beta,out float3 radiance,
    out float2 cone,out bool atom,out bool refracted,out float3 receiver,out float3 receiver_n,
    out float prev_pdf,out TiFootprint frame,out float3 origin,inout TiMedia media,
    inout TiSignals g,inout float3 primary,inout float3 fraction
#if TI_VCM
    ,out float reserved,out bool prior_connectable
#endif
){
    uint a0=ti_local_header(slot);
    uint4 hd=path_state.Load4(a0);
#if TI_TILE_RECORD
    hit.obj=hd.x>>12; hit.prim=hd.y;
#else
    hit.obj=hd.y; hit.prim=hd.z;
#endif
#if TI_LOCAL_CONE
    atom=false;
    refracted=false;
#else
    atom=(hd.w&1u)!=0;
    refracted=(hd.w&2u)!=0;
#endif
#if (TI_STANDARD && TI_NO_MAPS) || TI_ROUGH_BASE || TI_LINEAR_MAPS
#if TI_TILE_RECORD
    float4 a=asfloat(path_state.Load4(a0+TI_LOCAL_STEP));
    float4 b=asfloat(path_state.Load4(a0+2u*TI_LOCAL_STEP));
    float tail=asfloat(path_state.Load(ti_local_tail(slot)));
    hit.t=0;
    cone=0;
    hit.uv=asfloat(hd.zw);
    view=a.xyz;
    beta=float3(a.w,b.xy);
    radiance=float3(b.zw,tail);
#elif TI_LOCAL_SHORT || TI_PRIMARY_QUEUE
    float4 a=asfloat(path_state.Load4(a0+TI_LOCAL_STEP));
    float4 b=asfloat(path_state.Load4(a0+2u*TI_LOCAL_STEP));
    float2 tail=asfloat(path_state.Load2(ti_local_tail(slot)));
    hit.uv=a.xy;
    hit.t=0;
    cone=0;
    view=float3(asfloat(hd.w),a.zw);
    beta=b.xyz;
    radiance=float3(b.w,tail);
#else
    float4 a=asfloat(path_state.Load4(a0+1u*TI_LOCAL_STEP));
    float4 b=asfloat(path_state.Load4(a0+2u*TI_LOCAL_STEP));
    float4 c=asfloat(path_state.Load4(a0+3u*TI_LOCAL_STEP));
    hit.uv=a.xy;
#if TI_LOCAL_CONE
    hit.t=0;
    cone=float2(asfloat(hd.w),a.z);
#else
    hit.t=a.z;
    cone=0;
#endif
    view=float3(a.w,b.xy);
    beta=float3(b.zw,c.x);radiance=c.yzw;
#endif
#if TI_RESOLVE_AT_MATERIAL
    hit.position=hit.normal=0;
#else
    ti_resolve_geometry(hit,-view,true);
#endif
    a0+=4u*TI_LOCAL_STEP;
#if TI_ROUGH_BASE && !TI_LOCAL_CONE
    cone=asfloat(path_state.Load2(a0));
    a0+=16;
#endif
#else
    float4 ha=asfloat(path_state.Load4(a0+16));
    float4 hb=asfloat(path_state.Load4(a0+32));
    float4 hc=asfloat(path_state.Load4(a0+48));
    float4 hw=asfloat(path_state.Load4(a0+64));
    float4 hr=asfloat(path_state.Load4(a0+80));
    hit.position=ha.xyz;hit.t=ha.w;
    hit.normal=hb.xyz;hit.uv=float2(hb.w,hc.w);
    view=hc.xyz;beta=hw.xyz;radiance=hr.xyz;cone=float2(hw.w,hr.w);
    a0+=96;
#endif
    origin=receiver=receiver_n=0;
    prev_pdf=1;
    frame=(TiFootprint)0;
#if !TI_LOCAL_CONE && (!TI_SKY_ONLY || !TI_AREA_ONLY)
    float4 inc=asfloat(path_state.Load4(a0));
    receiver=inc.xyz;prev_pdf=inc.w;
    receiver_n=asfloat(path_state.Load3(a0+16));
    a0+=32;
#endif
#if (!TI_STANDARD || !TI_NO_MAPS) && !TI_ROUGH_BASE && !TI_LINEAR_MAPS
    frame.dx=asfloat(path_state.Load3(a0));
    frame.dy=asfloat(path_state.Load3(a0+12));
    frame.vx=asfloat(path_state.Load3(a0+24));
    frame.vy=asfloat(path_state.Load3(a0+36));
    a0+=48;
#endif
#if TI_PRIMARY_QUEUE
    // The suffix only needs its radiance and throughput in the loop.
    // Delay the ten immutable guide components until the path completes.
#elif TI_LOCAL_FILTER
    // The palette has no emission and an unlit primary never queues.
    float4 matte=asfloat(path_state.Load4(a0));
    float4 front=asfloat(path_state.Load4(a0+TI_LOCAL_STEP));
    g.diffuse=matte.xyz;g.distance=matte.w;
    g.emission=0;
    primary=front.xyz;
#if TI_LOCAL_FIXED
    fraction=float3(cone,front.w);
    cone=0;
#else
    fraction=float3(asfloat(path_state.Load2(a0+2u*TI_LOCAL_STEP)),front.w);
#endif
#elif TI_FILM_SINGLE
    float4 matte=asfloat(path_state.Load4(a0));
    g.diffuse=matte.xyz;g.distance=matte.w;
    g.emission=asfloat(path_state.Load3(a0+16));
#if TI_COVERAGE
    g.other_surface=path_state.Load(a0+28)!=0;
#endif
    primary=asfloat(path_state.Load3(a0+32));
    fraction=asfloat(path_state.Load3(a0+48));
    a0+=64;
#elif TI_SIGNALS || TI_GUIDING
    ti_load_guides(a0,g,primary,fraction);
    a0+=112+16*TI_GUIDING;
#endif
#if TI_SPATIAL
    float4 n=asfloat(path_state.Load4(a0)),albedo=asfloat(path_state.Load4(a0+16));
    g.normal=n.xyz;g.roughness=n.w;g.albedo=albedo.xyz;g.glass=albedo.w;
    g.transmitted=(hd.w&128u)!=0;
    primary=asfloat(path_state.Load3(a0+32));
    fraction=asfloat(path_state.Load3(a0+48));
    a0+=64;
#endif
#if TI_VCM
    uint2 partition=path_state.Load2(a0);
    reserved=asfloat(partition.x);prior_connectable=partition.y!=0;
    a0+=16;
#endif
#if !TI_SURFACE_ONLY && !TI_OPEN_ONLY
#if !TI_STANDARD
    origin=asfloat(path_state.Load3(a0));
    a0+=16;
#endif
    media.depth=(hd.w>>2)&15u;
    [loop]for(uint u=0;u<media.depth;u++){
#if TI_STANDARD && !TI_SINGLE_SOLID
        // Both ti_interior and ti_cross use the same palette IOR. Preserve
        // instance order, including nested objects sharing a material.
        uint obj=path_state.Load(a0+u*4);
        uint row=objects.Load(88u+80u*obj);
        media.ids[u]=obj;
        media.indices[u]=max(1.0f,read_image(0,int2(3,row)).z);
#else
        uint2 row=path_state.Load2(a0+u*8);
        media.ids[u]=row.x;media.indices[u]=asfloat(row.y);
#endif
    }
#endif
}
#else
// A lane can reserve at most one record. Preserve all floating-point bits.
void ti_local_save(uint2 p,TiHit hit,float3 view,float3 beta,float3 radiance,
    float2 cone,bool atom,bool refracted,float3 receiver,float3 receiver_n,
    float prev_pdf,TiFootprint frame,float3 origin,TiMedia media,
    TiSignals g,float3 primary,float3 fraction
#if TI_VCM
    ,float reserved,bool prior_connectable
#endif
){
    uint pixelId=p.x+p.y*settings.region.x;
#if TI_LOCAL_CONE && !TI_LOCAL_SHORT && !TI_PRIMARY_QUEUE
    // No medium, specular transmission or delta lobes. Distance has
    // already advanced the cone and no area light intersects this segment.
#if TI_LOCAL_FILTER && TI_LOCAL_FIXED
    // Level-zero textures never consume a ray footprint. Store both
    // components without rounding in its otherwise unused slots.
    cone=fraction.xy;
#endif
    uint flags=asuint(cone.x);
    float segment=cone.y;
#elif !TI_LOCAL_SHORT && !TI_PRIMARY_QUEUE
    float segment=hit.t;
    uint flags=(media.depth<<2)|uint(atom);
    flags|=uint(refracted)<<1;
    // Bits 2..5 hold the depth of the eight-entry medium stack.
#if TI_SPATIAL
    flags|=uint(g.transmitted)<<7;
#endif
#endif
    uint tile=ti_local_tile(p);
#if TI_ORDERED_MATH
    // Adjacent ray-generation lanes need not belong to the same tile.
    uint rank;
    local_counts.InterlockedAdd(tile*4,1u,rank);
    uint slot=ti_local_slot(tile,rank);
#else
    // An 8x8 compute group lies entirely within one tile.
    uint n=WaveActiveCountBits(true);
    uint baseSlot=0;
    if(WaveIsFirstLane())local_counts.InterlockedAdd(tile*4,n,baseSlot);
    uint slot=ti_local_slot(tile,WaveReadLaneFirst(baseSlot)+WavePrefixCountBits(true));
#endif
    uint at=ti_local_header(slot);
#if TI_TILE_RECORD
    uint key=(p.x%TI_LOCAL_SIDE)|((p.y%TI_LOCAL_SIDE)<<6)|(hit.obj<<12);
    path_state.Store4(at,uint4(key,hit.prim,asuint(hit.uv)));
    path_state.Store4(at+TI_LOCAL_STEP,asuint(float4(view,beta.x)));
    path_state.Store4(at+2u*TI_LOCAL_STEP,asuint(float4(beta.yz,radiance.xy)));
#if TI_CACHE_QUEUE
    path_state.Store4(ti_local_tail(slot),asuint(float4(radiance.z,fraction)));
    path_state.Store4(at+4u*TI_LOCAL_STEP,asuint(float4(g.diffuse,g.distance)));
#else
    path_state.Store(ti_local_tail(slot),asuint(radiance.z));
#endif
#elif TI_LOCAL_SHORT || TI_PRIMARY_QUEUE
    path_state.Store4(at,uint4(pixelId,hit.obj,hit.prim,asuint(view.x)));
    path_state.Store4(at+TI_LOCAL_STEP,asuint(float4(hit.uv,view.yz)));
    path_state.Store4(at+2u*TI_LOCAL_STEP,asuint(float4(beta,radiance.x)));
#if TI_PRIMARY_QUEUE
    // The first two split weights share the plane with radiance.yz.
    path_state.Store4(ti_local_tail(slot),asuint(float4(radiance.yz,fraction.xy)));
    at+=4u*TI_LOCAL_STEP;
#else
    path_state.Store2(ti_local_tail(slot),asuint(radiance.yz));
#endif
#else
    path_state.Store4(at,uint4(pixelId,hit.obj,hit.prim,flags));
#if (TI_STANDARD && TI_NO_MAPS) || TI_ROUGH_BASE || TI_LINEAR_MAPS
    path_state.Store4(at+1u*TI_LOCAL_STEP,asuint(float4(hit.uv,segment,view.x)));
    path_state.Store4(at+2u*TI_LOCAL_STEP,asuint(float4(view.yz,beta.xy)));
    path_state.Store4(at+3u*TI_LOCAL_STEP,asuint(float4(beta.z,radiance)));
    at+=4u*TI_LOCAL_STEP;
#if TI_ROUGH_BASE && !TI_LOCAL_CONE
    path_state.Store2(at,asuint(cone));
    at+=16;
#endif
#else
    path_state.Store4(at+16,asuint(float4(hit.position,hit.t)));
    path_state.Store4(at+32,asuint(float4(hit.normal,hit.uv.x)));
    path_state.Store4(at+48,asuint(float4(view,hit.uv.y)));
    path_state.Store4(at+64,asuint(float4(beta,cone.x)));
    path_state.Store4(at+80,asuint(float4(radiance,cone.y)));
    at+=96;
#endif
#endif
#if !TI_LOCAL_CONE && (!TI_SKY_ONLY || !TI_AREA_ONLY)
    path_state.Store4(at,asuint(float4(receiver,prev_pdf)));
    path_state.Store3(at+16,asuint(receiver_n));
    at+=32;
#endif
#if (!TI_STANDARD || !TI_NO_MAPS) && !TI_ROUGH_BASE && !TI_LINEAR_MAPS
    path_state.Store3(at,asuint(frame.dx));
    path_state.Store3(at+12,asuint(frame.dy));
    path_state.Store3(at+24,asuint(frame.vx));
    path_state.Store3(at+36,asuint(frame.vy));
    at+=48;
#endif
#if TI_CACHE_QUEUE
    // The tile record above already contains the complete radiance split.
#elif TI_LOCAL_FILTER
    path_state.Store4(at,asuint(float4(g.diffuse,g.distance)));
    path_state.Store4(at+TI_LOCAL_STEP,asuint(float4(primary,fraction.z)));
#if !TI_LOCAL_FIXED
    path_state.Store2(at+2u*TI_LOCAL_STEP,asuint(fraction.xy));
#endif
#elif TI_FILM_SINGLE
    // Sample zero publishes the immutable guides before compacting.
    // Only the in-progress radiance split crosses the queue boundary.
    path_state.Store4(at,asuint(float4(g.diffuse,g.distance)));
#if TI_COVERAGE
    path_state.Store4(at+16,uint4(asuint(g.emission),uint(g.other_surface)));
#else
    path_state.Store3(at+16,asuint(g.emission));
#endif
    path_state.Store3(at+32,asuint(primary));
    path_state.Store3(at+48,asuint(fraction));
    at+=64;
#elif TI_SIGNALS || TI_GUIDING
    ti_save_guides(at,g,primary,fraction);
    at+=112+16*TI_GUIDING;
#endif
#if TI_SPATIAL
    path_state.Store4(at,asuint(float4(g.normal,g.roughness)));
    path_state.Store4(at+16,asuint(float4(g.albedo,g.glass)));
    path_state.Store3(at+32,asuint(primary));
    path_state.Store3(at+48,asuint(fraction));
    at+=64;
#endif
#if TI_VCM
    path_state.Store2(at,uint2(asuint(reserved),uint(prior_connectable)));
    at+=16;
#endif
#if !TI_SURFACE_ONLY && !TI_OPEN_ONLY
#if !TI_STANDARD
    // Only free flight needs the origin of the preceding segment.
    path_state.Store3(at,asuint(origin));
    at+=16;
#endif
    [loop]for(uint u=0;u<media.depth;u++){
#if TI_STANDARD && !TI_SINGLE_SOLID
        path_state.Store(at+u*4,media.ids[u]);
#else
        path_state.Store2(at+u*8,uint2(media.ids[u],asuint(media.indices[u])));
#endif
    }
#endif
}
#endif
#endif
