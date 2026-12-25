// Update reads only previously resolved lighting. Query sees the results
// after resolve. World-space grid spacing doubles with distance.
uint ti_rc_level(float3 position){
    float3 delta=position+1e-4f-asfloat(TI_RAW(2)).xyz;
    return uint(clamp(floor(0.5f*log2(max(dot(delta,delta),1e-10f))),1.0f,120.0f));
}
uint2 ti_rc_surface(float3 position,float3 normal,uint level){
    float3 cell=floor((position+1e-4f)/ti_rc_side(level));
    if(!all(abs(cell)<=65536.0f))return 0;
    uint3 signs=uint3(normal < -0.001f);
    return ti_rc_key(int3(cell),level,signs.x+2u*signs.y+4u*signs.z);
}

// Remove the receiver's color before sharing a voxel. The same factor
// restores the local material at a query or an update resampling hit.
float3 ti_rc_material(float4 m[16],float eta){
    float3 base=saturate(m[0].rgb);
    float metal=saturate(m[1].x);
    float r=(1-eta)/(1+eta);
    float3 f0=lerp(r*r*saturate(m[4].rgb*m[4].w),base,metal);
    float reflectance=(1+20*ti_luma(f0))/21;
    return max(0.05f,base*(1-metal)*(1-saturate(m[8].z)))+max(f0,0.02f)*reflectance;
}
bool ti_sharc_lookup(uint id,out float3 light){
    light=0;
    if(id==~0u)return false;
    float4 cached=ti_rc_unpack(frame_grid.Load2(ti_rc_history(id)));
    light=cached.xyz;
    return cached.w>0.0f;
}

#if TI_FRAME_SEED
uint ti_rc_insert(uint2 key){
    if(!key.x)return ~0u;
    uint base=ti_rc_start(key),freeMask;
    uint existing=ti_rc_probe(base,key,freeMask);
    if(existing!=~0u)return existing;
    // A writer may finish a concurrent claim with the same first word.
    // All contenders claim in increasing slot order. Only resolve evicts.
    [loop]while(freeMask!=0u){
        uint id=base+firstbitlow(freeMask);
        uint a=TI_SHARC_BASE+id*8u,old;
        frame_grid.InterlockedCompareExchange(a,0u,key.x,old);
        if(!old||old==key.x){
            frame_grid.InterlockedCompareExchange(a+4u,0u,key.y,old);
            if(!old||old==key.y)return id;
        }
        freeMask&=freeMask-1u;
    }
    return ~0u;
}

void ti_rc_add(uint id,float3 light,bool newSample){
    if(id==~0u)return;
    uint a=ti_rc_sum(id);
    if(!all(isfinite(light))||any(light>=65536.0f)){
        frame_grid.InterlockedOr(a+12u,0x80000000u);
        return;
    }
    uint3 value=uint3(round(max(light,0.0f)*65536.0f)),old;
    frame_grid.InterlockedAdd(a,value.x,old.x);
    frame_grid.InterlockedAdd(a+4u,value.y,old.y);
    frame_grid.InterlockedAdd(a+8u,value.z,old.z);
    if(newSample)frame_grid.InterlockedAdd(a+12u,1u);
    if(any(old>~value))frame_grid.InterlockedOr(a+12u,0x80000000u);
}

// Average a wave of full update paths before taking the logarithm. This
// includes paths with zero contribution and avoids per-ray hot atomics.
void ti_rc_measure(float intensity){
    float mean=WaveActiveSum(isfinite(intensity)?max(intensity,0.f):0.f)/float(WaveActiveCountBits(true));
    if(mean>0.0f && WaveIsFirstLane()){
        uint v=uint(round(64.0f*clamp(40.0f+log2(mean),0.0f,64.0f)));
        uint addr=ti_rc_meter(),old;
        frame_grid.InterlockedAdd(addr+4u,v,old);
        frame_grid.InterlockedAdd(addr+8u,1u);
        if(old>~v)frame_grid.InterlockedOr(addr+12u,1u);
    }
}

float3 ti_rc_filter(float3 rgb,float limit){
    // A per-sample luminance cutoff would admit much larger blue outliers
    // than green ones. Keep metering photometric, but limit RGB symmetrically.
    return rgb*min(1.0f,limit/max(1e-20f,dot(rgb,1.0f/3.0f)));
}

// Each segment contributes to its own cell and the three preceding vertices.
// Only the current cell gains a sample. A miss or a resampled suffix can
// contribute upstream, but cannot increase the confidence in its source.
struct TiRcUpdate {
    uint3 previous;
    float3 recent,older,oldest;
    uint current;
    float3 arrival,beforeDirect;
    float3 lumaWeight;
    float meter,limit;
#if TI_ORCA
    float3 sum,weight;
#endif
};
TiRcUpdate ti_rc_begin(){
    TiRcUpdate u=(TiRcUpdate)0;
    u.current=~0u;
    u.previous=~0u;
    u.arrival=1;
    u.lumaWeight=float3(0.2126f,0.7152f,0.0722f);
    u.limit=asfloat(frame_grid.Load(ti_rc_meter()));
    if(!(u.limit>0.0f))u.limit=65536.0f;
#if TI_ORCA
    u.weight=1;
#endif
    return u;
}
void ti_rc_contribute(inout TiRcUpdate u,float3 incoming){
    u.meter+=dot(incoming,u.lumaWeight);
#if TI_ORCA
    u.sum+=u.weight*incoming;
#endif
    // Limit an outlier at its source, before demodulation and propagation.
    // Emission travels upstream only. ORCA and the view keep their own signal.
    if(u.current!=~0u){
        float3 local=ti_rc_filter(incoming-u.beforeDirect,u.limit);
        ti_rc_add(u.current,local/u.arrival,true);
        incoming=local+u.beforeDirect;
    }
    incoming=ti_rc_filter(incoming,u.limit);
    ti_rc_add(u.previous.x,incoming*u.recent,false);
    ti_rc_add(u.previous.y,incoming*u.older,false);
    ti_rc_add(u.previous.z,incoming*u.oldest,false);
}
void ti_rc_advance(inout TiRcUpdate u,float3 outgoing){
    u.lumaWeight*=outgoing;
    u.previous=uint3(u.current,u.previous.xy);
    u.oldest=u.older*outgoing;
    u.older=u.recent*outgoing;
    u.recent=outgoing/u.arrival;
    u.arrival=1;
    u.current=~0u;
#if TI_ORCA
    u.weight*=outgoing;
#endif
}
#endif
