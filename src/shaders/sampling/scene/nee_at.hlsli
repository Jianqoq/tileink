// Each source has support in the current global table. For a local draw,
// the previous bank owns both the sorted IDs and their run membership.
// Rebuilding or splitting a patch cannot change the PDF of a previous list.
static uint ti_at_list;
static uint ti_at_hit_id;
static uint ti_at_seed;
static uint ti_at_slots;
static uint ti_at_next_slots;

void ti_at_start(uint offset,float3 position){
    ti_at_list=0;
    if(offset!=0u){if((nee_prior.Load(offset)>>8)!=0u)ti_at_list=offset;}
    ti_at_slots=ti_at_list!=0u?2u:0u;
    float3 d=position-asfloat(TI_RAW(2)).xyz;
    float pitch=ti_at_pitch(d,asfloat(TI_RAW(6).x),TI_RAW(6).y);
    int3 cell=int3(floor(d/pitch));
    ti_at_seed=nee_output.Load(ti_at_cell(cell,pitch))&0x1fffffu;
    // A hash collision must not steer the continuation toward a distant
    // emitter. Only accept cells the winning patch actually seeded.
    if(ti_at_seed!=0u){
        float3 center=asfloat(nee_output.Load3(ti_at_shapes()+16u*(ti_at_seed-1u)));
        float3 delta=center-asfloat(TI_RAW(2)).xyz;
        if(ti_at_pitch(delta,asfloat(TI_RAW(6).x),TI_RAW(6).y)!=pitch ||
           any(abs(floor(delta/pitch)-float3(cell))>1))ti_at_seed=0u;
    }
}
// Keep the originating mixture alive until the competing emission / sky
// density has been evaluated. Tile offsets are byte-aligned.
void ti_at_suspend(uint2 p){
    nee_output.Store2(ti_at_pixel(p)+16u,uint2(ti_at_list|ti_at_slots,ti_at_seed|(ti_at_next_slots<<24)));
}
void ti_at_resume(uint2 p){
    uint2 state=nee_output.Load2(ti_at_pixel(p)+16u);
    ti_at_list=state.x&~3u;
    ti_at_slots=state.x&3u;
    ti_at_next_slots=state.y>>24;
    ti_at_seed=state.y&0x1fffffu;
}
void ti_at_vertex(uint bounce,bool volume){
    if(bounce>0u || volume){
        ti_at_seed=0;
        ti_at_slots=volume?0u:ti_at_next_slots;
    }
}
void ti_at_scatter(float distance,float spread,float diameter){
    // Project the additional cone width onto the jittered 8x8 neighborhood.
    // A wide lobe breaks the correlation with the original camera tile.
    float pixels=distance*spread/max(1e-12f,diameter);
    uint slots=pixels<=4.0f?2u:(pixels<=8.0f?1u:0u);
    ti_at_next_slots=min(ti_at_slots,slots);
}
uint ti_at_record(uint key){return nee_output.Load(ti_at_counts()+4u*(key+1u));}
float ti_at_global_mass(uint key){
    uint rec=ti_at_record(key);
    return float(rec&0xffffffu)/(float(nee_output.Load(ti_at_counts()))*float(ti_at_width(rec)));
}
float ti_at_tile_mass(uint id){
    uint lo=0;
    [unroll]for(uint step=64u;step>0u;step/=2u){
        uint packed=nee_prior.Load(ti_at_list+4u*(lo+step));
        if((packed>>8)<=id)lo+=step;
    }
    uint entry=nee_prior.Load(ti_at_list+4u*lo);
    return (entry>>8)==id?float(entry&255u)/128.0f:0;
}
float ti_at_mixture(uint key,float priorMass){
    uint rec=ti_at_record(key);
    float globalMass=float(rec&0xffffffu)/float(nee_output.Load(ti_at_counts()));
    float early=ti_at_seed!=0u?0.25f:0;
    float local=float(ti_at_slots)*0.25f;
    float mass=globalMass*(1.0f-early-local);
    if(ti_at_leader(key,rec)+1u==ti_at_seed)mass+=early;
    return mass/float(ti_at_width(rec))+priorMass*local;
}
float ti_at_mass(uint key){
    float prior=0;
    if(ti_at_slots!=0u){
        uint rec=nee_prior.Load(ti_at_counts()+4u*(key+1u));
        prior=ti_at_tile_mass(ti_at_leader(key,rec)+1u)/float(ti_at_width(rec));
    }
    return ti_at_mixture(key,prior);
}
uint ti_at_draw(float2 u,out float weight){
    // The residue within a stratum is independent of the table lookup.
    // The selected triangle still samples its own area, texture and opacity.
    uint slot=uint(4.0f*u.x);
    float member=frac(4.0f*u.x+float(slot)*0.41421356f);
    uint key;
    if(slot<ti_at_slots){
        uint entry=nee_prior.Load(ti_at_list+4u*min(127u,uint(u.y*128u)));
        uint id=entry>>8;
        uint count=ti_at_width(nee_prior.Load(ti_at_counts()+4u*id));
        key=id-1u+uint(member*float(count));
        weight=rcp(ti_at_mixture(key,float(entry&255u)/(128.0f*float(count))));
    }else{
        if(ti_at_seed!=0u && slot==ti_at_slots){
            key=ti_at_seed-1u;
        }else{
            uint total=nee_output.Load(ti_at_counts());
            key=nee_output.Load(ti_at_proxies()+4u*min(total-1u,uint(u.y*float(total))));
        }
        key+=uint(member*float(ti_at_width(ti_at_record(key))));
        weight=rcp(ti_at_mass(key));
    }
    return key;
}
// Weighted reservoir over the actual visible contributions along this path.
// No extra ray and no prior radiance enters this frame's estimator.
void ti_at_offer(uint2 p,uint event,uint key,float3 value){
    float w=ti_luma(value);
    if(!(w>0 && isfinite(w)))return;
    // Damp dominant global lights so local proposals can discover lamps
    // with a small footprint. Only the learning signal is reweighted.
    if((event&1u)==0u)w*=pow(max(1e-6f,ti_at_global_mass(key)),-0.65f);
    w=min(w,65504.0f);
    uint a=ti_at_pixel(p)+8u;
    uint2 old=nee_output.Load2(a);
    float total=asfloat(old.y)+w;
    if(!isfinite(total))return;
    uint h=ti_pcg(a^ti_pcg(settings.region.w)^ti_pcg(event+0x75a1287bu));
    float u=float(h>>8u)*(1.0f/16777216.0f);
    nee_output.Store2(a,uint2(u*total<w?key+1u:old.x,asuint(total)));
}
