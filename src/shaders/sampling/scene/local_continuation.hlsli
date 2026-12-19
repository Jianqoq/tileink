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
#ifndef TI_LOCAL_SPLIT
#define TI_LOCAL_SPLIT 1u
#endif
// One counter per screen region. State storage is reused by successive
// horizontal bands. Both dispatches address the same original pixel.
uint ti_local_tile(uint2 p){
    return p.x/TI_LOCAL_SIDE+(p.y/TI_LOCAL_SIDE)*((settings.region.x+TI_LOCAL_SIDE-1u)/TI_LOCAL_SIDE);
}
uint ti_local_address(uint tile,uint rank){
    return ((tile-asuint(settings.gates.w))*TI_LOCAL_SIDE*TI_LOCAL_SIDE+rank)*TI_RAW(3).w;
}
#if TI_LOCAL_RESUME
bool ti_local_pop(inout uint2 p,uint lane,out uint address){
    address=0;
    // Padding groups on the final band can fall entirely outside the image.
    if(any(p/TI_LOCAL_SIDE*TI_LOCAL_SIDE>=settings.region.xy))return false;
    uint tile=ti_local_tile(p);
    uint2 group=(p%TI_LOCAL_SIDE)/8u;
    uint rank=(group.y*(TI_LOCAL_SIDE/8u)+group.x)*64u+lane;
    if(rank>=local_counts.Load(tile*4))return false;
    address=ti_local_address(tile,rank);
    uint id=path_state.Load(address);
    p=uint2(id%settings.region.x,id/settings.region.x);
    return true;
}
void ti_local_load(uint a0,out TiHit hit,out float3 view,out float3 beta,out float3 radiance,
    out float2 cone,out bool atom,out bool refracted,out float3 receiver,out float3 receiver_n,
    out float prev_pdf,out TiFootprint frame,out float3 origin,inout TiMedia media,
    inout TiSignals g,inout float3 primary,inout float3 fraction,inout bool reused
#if TI_VCM
    ,out float reserved,out bool prior_connectable
#endif
){
    uint4 hd=path_state.Load4(a0);
    hit.obj=hd.y; hit.prim=hd.z;
    atom=(hd.w&1u)!=0;
    refracted=(hd.w&2u)!=0;
#if TI_STANDARD && TI_NO_MAPS
    float4 a=asfloat(path_state.Load4(a0+16));
    float4 b=asfloat(path_state.Load4(a0+32));
    float4 c=asfloat(path_state.Load4(a0+48));
    hit.uv=a.xy;hit.t=a.z;
    view=float3(a.w,b.xy);
    beta=float3(b.zw,c.x);radiance=c.yzw;
    cone=0;
    ti_resolve_geometry(hit,-view,true);
    a0+=64;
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
#if !TI_SKY_ONLY || !TI_AREA_ONLY
    float4 inc=asfloat(path_state.Load4(a0));
    receiver=inc.xyz;prev_pdf=inc.w;
    receiver_n=asfloat(path_state.Load3(a0+16));
    a0+=32;
#endif
#if !TI_STANDARD || !TI_NO_MAPS
    frame.dx=asfloat(path_state.Load3(a0));
    frame.dy=asfloat(path_state.Load3(a0+12));
    frame.vx=asfloat(path_state.Load3(a0+24));
    frame.vy=asfloat(path_state.Load3(a0+36));
    a0+=48;
#endif
#if TI_REPLAY
    reused=(hd.w&64u)!=0;
#endif
#if TI_FILM_SINGLE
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
#if !TI_SURFACE_ONLY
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
// Every active lane belongs to a single 8x8 group wholly inside one region.
// A lane can reserve at most one record. Preserve all floating-point bits.
void ti_local_save(uint2 p,TiHit hit,float3 view,float3 beta,float3 radiance,
    float2 cone,bool atom,bool refracted,float3 receiver,float3 receiver_n,
    float prev_pdf,TiFootprint frame,float3 origin,TiMedia media,
    TiSignals g,float3 primary,float3 fraction,bool reused
#if TI_VCM
    ,float reserved,bool prior_connectable
#endif
){
    uint pixelId=p.x+p.y*settings.region.x;
    uint flags=(media.depth<<2)|uint(atom);
    flags|=uint(refracted)<<1;
    // Bits 2..5 hold the depth of the eight-entry medium stack.
#if TI_REPLAY
    flags|=uint(reused)<<6;
#endif
#if TI_SPATIAL
    flags|=uint(g.transmitted)<<7;
#endif
    uint tile=ti_local_tile(p);
    uint n=WaveActiveCountBits(true);
    uint baseSlot=0;
    if(WaveIsFirstLane())local_counts.InterlockedAdd(tile*4,n,baseSlot);
    uint at=ti_local_address(tile,WaveReadLaneFirst(baseSlot)+WavePrefixCountBits(true));
    path_state.Store4(at,uint4(pixelId,hit.obj,hit.prim,flags));
#if TI_STANDARD && TI_NO_MAPS
    path_state.Store4(at+16,asuint(float4(hit.uv,hit.t,view.x)));
    path_state.Store4(at+32,asuint(float4(view.yz,beta.xy)));
    path_state.Store4(at+48,asuint(float4(beta.z,radiance)));
    at+=64;
#else
    path_state.Store4(at+16,asuint(float4(hit.position,hit.t)));
    path_state.Store4(at+32,asuint(float4(hit.normal,hit.uv.x)));
    path_state.Store4(at+48,asuint(float4(view,hit.uv.y)));
    path_state.Store4(at+64,asuint(float4(beta,cone.x)));
    path_state.Store4(at+80,asuint(float4(radiance,cone.y)));
    at+=96;
#endif
#if !TI_SKY_ONLY || !TI_AREA_ONLY
    path_state.Store4(at,asuint(float4(receiver,prev_pdf)));
    path_state.Store3(at+16,asuint(receiver_n));
    at+=32;
#endif
#if !TI_STANDARD || !TI_NO_MAPS
    path_state.Store3(at,asuint(frame.dx));
    path_state.Store3(at+12,asuint(frame.dy));
    path_state.Store3(at+24,asuint(frame.vx));
    path_state.Store3(at+36,asuint(frame.vy));
    at+=48;
#endif
#if TI_FILM_SINGLE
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
#if !TI_SURFACE_ONLY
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
