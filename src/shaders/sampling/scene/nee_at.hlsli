// Each source has support in the current global table. For a local draw,
// the previous bank owns both the sorted IDs and their run membership.
// Rebuilding or splitting a patch cannot change the PDF of a previous list.
static uint ti_at_list;
static uint ti_at_hit_id;
static uint ti_at_seed;
static uint ti_at_slots;
static uint ti_at_next_slots;
static float ti_at_length;

void ti_at_start(uint offset,float3 position){
    ti_at_list=0;
    if(offset!=0u){if((nee_prior.Load(offset)>>8)!=0u)ti_at_list=offset;}
    ti_at_slots=ti_at_list!=0u?3u:0u;
    float3 d=position-asfloat(TI_RAW(2)).xyz;
    ti_at_length=length(d);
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
    nee_output.Store2(ti_at_pixel(p)+16u,uint2(ti_at_list|ti_at_slots,(asuint(ti_at_length)&~3u)|ti_at_next_slots));
}
void ti_at_resume(uint2 p){
    uint2 state=nee_output.Load2(ti_at_pixel(p)+16u);
    ti_at_list=state.x&~3u;
    ti_at_slots=state.x&3u;
    ti_at_length=asfloat(state.y&~3u);
    ti_at_next_slots=state.y&3u;
    ti_at_seed=0;
}
void ti_at_vertex(uint bounce,bool volume){
    if(bounce>0u || volume){
        ti_at_seed=0;
        ti_at_slots=volume?0u:ti_at_next_slots;
    }
}
void ti_at_scatter(float distance,float diameter){
    ti_at_length+=distance;
    ti_at_next_slots=diameter<0.3f*ti_at_length?ti_at_slots:0u;
}
uint ti_at_record(uint key){return nee_output.Load(ti_at_counts()+4u*(key+1u));}
float ti_at_global_mass(uint key){
    uint rec=ti_at_record(key);
    return float(rec&0xffffffu)/(float(nee_output.Load(ti_at_counts()))*float(ti_at_width(rec)));
}
float ti_at_tile_mass(uint id){
    // The tile contains 128 sorted keys, including repeated draws. First
    // choose a half, then read all three pivots of each level in parallel.
    // Using <= everywhere keeps the last matching key across a split.
    uint lo=(nee_prior.Load(ti_at_list+256u)>>8)<=id?64u:0u;
    [unroll]for(uint step=16u;step>0u;step/=4u){
        uint p=ti_at_list+4u*lo;
        uint left=nee_prior.Load(p+4u*step)>>8u;
        uint mid=nee_prior.Load(p+8u*step)>>8u;
        uint right=nee_prior.Load(p+12u*step)>>8u;
        lo+=step*(uint(id>=left)+uint(id>=mid)+uint(id>=right));
    }
    uint entry=nee_prior.Load(ti_at_list+4u*lo);
    return (entry>>8)==id?float(entry&255u)/128.0f:0;
}
// The two proposal PDFs are measured over individual lights. The
// previous table can still refer to a different triangle partition.
float ti_at_mass(uint key){
    float mass=ti_at_global_mass(key);
    if(ti_at_slots!=0u){
        uint rec=nee_prior.Load(ti_at_counts()+4u*(key+1u));
        mass+=ti_at_tile_mass(ti_at_leader(key,rec)+1u)/float(ti_at_width(rec));
    }
    return mass;
}
uint ti_at_draw(float2 u,out float weight,bool local=false,bool spatial=false){
    float member=min(0.99999994f,u.x);
    if(spatial){
        uint first=ti_at_seed-1u;
        uint size=ti_at_width(ti_at_record(first));
        weight=float(size);
        return first+uint(member*float(size));
    }
    if(local){
        uint entry=nee_prior.Load(ti_at_list+4u*min(127u,uint(u.y*128u)));
        uint id=entry>>8;
        uint count=ti_at_width(nee_prior.Load(ti_at_counts()+4u*id));
        weight=128.0f*float(count)/float(entry&255u);
        return id-1u+uint(member*float(count));
    }
    uint total=nee_output.Load(ti_at_counts());
    uint first=nee_output.Load(ti_at_proxies()+4u*min(total-1u,uint(u.y*float(total))));
    uint rec=ti_at_record(first);
    weight=float(total)*float(ti_at_width(rec))/float(rec&0xffffffu);
    return first+uint(member*float(ti_at_width(rec)));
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
    bool far_event=event>1u && ti_at_slots==0u;
    uint vote=(key+1u)|(far_event?TI_AT_FAR:0u);
    nee_output.Store2(a,uint2(u*total<w?vote:old.x,asuint(total)));
}
