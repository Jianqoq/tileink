// Each source has support in the current global table. For a local draw,
// the previous bank owns both the sorted IDs and their run membership.
// Rebuilding or splitting a patch cannot change the PDF of a previous list.
// Falcor LightTileRIS separates candidate loads and receiver evaluation.
// Keep this renderer's original samples and default stratum layout.
#if TI_RAW_SINGLE_DISPATCH && !defined(TI_AT_DRAWS)
#define TI_PREPARED_NEE_PDF 1
#endif
static uint ti_at_list;
static uint ti_at_hit_id;
static uint ti_at_seed;
static uint ti_at_slots;
static uint ti_at_next_slots;
static float ti_at_length;

void ti_at_start(uint offset,float3 position){
    ti_at_list=0;
    if(offset!=0u){if(ti_at_tile_run(nee_prior.Load(offset))!=0u)ti_at_list=offset;}
#ifdef TI_AT_TILE_DRAWS
    ti_at_slots=ti_at_list!=0u?TI_AT_TILE_DRAWS:0u;
#else
    ti_at_slots=ti_at_list!=0u?3u:0u;
#endif
    float3 d=position-asfloat(TI_RAW(2)).xyz;
    ti_at_length=length(d);
#if TI_SKIP_SPATIAL
    ti_at_seed=0u;
#else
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
#endif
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
#if TI_TUNE_FEEDBACK
    ti_at_next_slots=diameter<asfloat(TI_RAW(23).z)*ti_at_length?ti_at_slots:0u;
#else
    ti_at_next_slots=diameter<0.3f*ti_at_length?ti_at_slots:0u;
#endif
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
        if(ti_at_indexed_tile_mass()){
            return mass+float(nee_prior.Load(ti_at_list+4u*key)>>16u)*(1.0f/16384.0f);
        }
        uint rec=nee_prior.Load(ti_at_counts()+4u*(key+1u));
        uint run=ti_at_run(ti_at_leader(key,rec),ti_at_width(rec));
        mass+=ti_at_tile_mass(run)/float(ti_at_width(rec));
    }
    return mass;
}
static const float2 ti_at_step=float2(0.41421356f,0.61803399f);
uint ti_at_resolve(float x,uint proxy,uint total,bool local,bool spatial,out float weight){
    float member=min(0.99999994f,x);
    if(spatial){
        uint first=ti_at_seed-1u;
        uint size=ti_at_width(ti_at_record(first));
        weight=float(size);
        return first+uint(member*float(size));
    }
    if(local){
        uint run=ti_at_tile_run(proxy);
        uint count=ti_at_span(run);
        weight=128.0f*float(count)/float(proxy&255u);
        return ((run-count)>>1u)+uint(member*float(count));
    }
    uint run=proxy&TI_AT_RUN_MASK;
    uint width=ti_at_span(run);
    uint first=(run-width)>>1u;
    uint count=proxy>>21u;
    [branch]if(count==TI_AT_COUNT_ESCAPE)count=ti_at_record(first)&0xffffffu;
    weight=float(total)*float(width)/float(count);
    return first+uint(member*float(width));
}
uint ti_at_draw(float2 u,out float weight,bool local=false,bool spatial=false){
    uint total=0,proxy=0;
    if(!spatial){
        if(local)proxy=nee_prior.Load(ti_at_list+4u*min(127u,uint(u.y*128u)));
        else{
            total=nee_output.Load(ti_at_counts());
            proxy=nee_output.Load(ti_at_proxies()+4u*min(total-1u,uint(u.y*float(total))));
        }
    }
    return ti_at_resolve(u.x,proxy,total,local,spatial,weight);
}
#if ((TI_HIT_QUEUE && !TI_HIT_DRIVEN) || TI_PREPARED_NEE_PDF) && !defined(TI_AT_DRAWS)
#define TI_AT_PREFETCH 1
// The last two slots always come from the global table. The first three
// share a source because the tile budget is either zero or three. A
// spatial proposal can replace slot zero without shifting any other draw.
struct TiAtBatch { uint3 front; uint2 back; uint total; };
TiAtBatch ti_at_batch(float y){
    TiAtBatch batch;
    batch.total=nee_output.Load(ti_at_counts());
    uint base=ti_at_proxies();
    float2 q=frac(y+float2(3,4)*ti_at_step.y);
    uint2 b=base+4u*min(batch.total-1u,uint2(q*float(batch.total)));
    batch.back=uint2(nee_output.Load(b.x),nee_output.Load(b.y));
    float3 p=frac(y+float3(0,1,2)*ti_at_step.y);
    if(ti_at_slots!=0u){
        uint3 a=ti_at_list+4u*min(127u,uint3(p*128.0f));
        batch.front=uint3(nee_prior.Load(a.x),nee_prior.Load(a.y),nee_prior.Load(a.z));
    }else{
        uint3 a=base+4u*min(batch.total-1u,uint3(p*float(batch.total)));
        batch.front=uint3(nee_output.Load(a.x),nee_output.Load(a.y),nee_output.Load(a.z));
    }
    return batch;
}
#endif
// Weighted reservoir over the actual visible contributions along this path.
// No extra ray and no prior radiance enters this frame's estimator.
void ti_at_offer(uint2 p,uint event,uint key,float3 value){
    // Each camera pass resets this record. Earlier strata still sample
    // exactly the same lights, but their votes would be overwritten.
#if TI_FIRST_STRATUM
    return;
#else
#if TI_MULTI_GUIDES && !TI_GUIDE_PAIR
    if(settings.options.w+1u!=settings.features.z)return;
#endif
    float w=ti_luma(value);
    if(!(w>0 && isfinite(w)))return;
    // Damp dominant global lights so local proposals can discover lamps
    // with a small footprint. Only the learning signal is reweighted.
#if TI_TUNE_FEEDBACK
    if((event&1u)==0u)w*=pow(max(1e-6f,ti_at_global_mass(key)),-asfloat(TI_RAW(23).w));
#else
    if((event&1u)==0u)w*=pow(max(1e-6f,ti_at_global_mass(key)),-0.65f);
#endif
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
#endif
}
