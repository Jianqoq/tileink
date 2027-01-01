// Byte offsets within one frame. Rear storage is scratch for the global
// distribution. Pixels, lists, votes, run membership and signatures survive.
uint ti_at_pixel(uint2 p){return (p.x+p.y*AT_SIZE.x)*24u;}
uint ti_at_tiles(){return AT_SIZE.x*AT_SIZE.y*24u;}
uint2 ti_at_grid(){return (AT_SIZE+14u)/8u;}
uint2 ti_at_shift(uint f){return uint2(3u*f,5u*f)&7u;}
uint ti_at_tile(uint2 p,uint f){
    uint2 cell=(p+ti_at_shift(f))/8u;
    return ti_at_tiles()+512u*(cell.x+ti_at_grid().x*cell.y);
}
uint ti_at_bins(){return ti_at_tiles()+ti_at_grid().x*ti_at_grid().y*512u;}
uint ti_at_counts(){return ti_at_bins()+(AT_LIGHTS+1u)*4u;}
uint ti_at_ends(){return ti_at_counts()+(AT_LIGHTS+1u)*4u;}
uint ti_at_blocks(){return ti_at_ends()+AT_LIGHTS*4u;}
uint ti_at_signatures_for(uint n){return ti_at_bins()+(3u*n+2u+(n+63u)/64u)*4u;}
uint ti_at_signatures(){return ti_at_signatures_for(AT_LIGHTS);}
uint ti_at_shapes(){return ti_at_signatures()+AT_LIGHTS*4u;}
// After lighting the spatial proposal shapes are dead. Space adjacent
// counters by one float4 in that storage, keeping the total separate.
// The half-resolution pass can clear one word per invocation. Tiny
// outputs with more lights than invocations keep their packed counters.
uint2 ti_at_half_size(){return (AT_SIZE+1u)/2u;}
bool ti_at_spread_votes(){uint2 n=ti_at_half_size();return AT_LIGHTS<=n.x*n.y;}
uint ti_at_vote_addr(uint id){
    return ti_at_spread_votes()?ti_at_shapes()+16u*(id-1u):ti_at_bins()+4u*id;
}
#if TI_AT_STRIPED_VOTES
// Partial integer histograms follow the approach discussed by Sakharnykh
// (2015). See docs/native/experiments/rough-glass-path-profile.md.
// The path queue is dead when feedback finishes. The neighborhood writes
// only at even x/y, leaving the old queue words at odd x available.
uint ti_at_stripe_addr(uint id,uint tile){
    uint stripe=tile&(TI_AT_VOTE_STRIPES-1u);
    return ti_at_pixel(uint2((stripe&~1u)+1u,id))+16u+4u*(stripe&1u);
}
#endif
uint ti_at_seeds(){return ti_at_shapes()+AT_LIGHTS*16u;}
uint ti_at_cells(){return min(4u*AT_LIGHTS,262144u);}
uint ti_at_proxies(){return ti_at_seeds()+4u*ti_at_cells();}

// A camera-relative grid spans a similar number of pixels at every depth.
// Hash collisions can only change the proposal, never the light visibility.
float ti_at_pitch(float3 delta,float pixel,uint perspective){
    float span=pixel*(perspective!=0u?length(delta):1.0f);
    return exp2(ceil(log2(max(1e-8f,span*32.0f))));
}
uint ti_at_cell(int3 cell,float pitch){
    uint3 h=asuint(cell)*uint3(73856093u,19349663u,83492791u);
    uint k=h.x^h.y^h.z^asuint(pitch);
    k=(k^(k>>16))*0x7feb352du;
    return ti_at_seeds()+4u*((k^(k>>15))%ti_at_cells());
}
// The upper bits of a count encode a power-of-two run of triangle keys.
uint ti_at_width(uint record){return 1u<<(record>>24);}
uint ti_at_leader(uint key,uint record){return key&~(ti_at_width(record)-1u);}

// Twice the midpoint of a nonempty aligned run. Because first is a
// multiple of width, its lowest set bit gives the width without a second
// table lookup. Disjoint runs keep their order and zero stays reserved.
uint ti_at_run(uint first,uint width){return 2u*first+width;}
uint ti_at_span(uint run){return run&(~run+1u);}
uint ti_at_first(uint run){return (run&(run-1u))>>1u;}

// Up to 128 emitters, a run fits in eight bits. The upper half of each
// tile word can also carry the previous-frame PDF for the emitter at
// that index, independently of the sorted sample in the lower half.
bool ti_at_indexed_tile_mass(){return AT_LIGHTS<=128u;}
uint ti_at_tile_run(uint entry){
    return (entry>>8u)&(ti_at_indexed_tile_mass()?255u:0xffffffu);
}
// At most 2^20 sources. An unusually large ticket count escapes to the
// original 24-bit count without rounding the selection probability.
static const uint TI_AT_RUN_MASK=0x1fffffu;
static const uint TI_AT_COUNT_ESCAPE=2047u;

// One weighted light identifier, independent of the radiance estimator.
// Top bit identifies a vote for global sampling only.
static const uint TI_AT_FAR=0x80000000u;
static const float TI_AT_FADE=0.005f;
uint ti_at_hash(uint v){
    v=(v^(v>>16))*0x7feb352du;
    v=(v^(v>>15))*0x846ca68bu;
    return v^(v>>16);
}
uint2 ti_at_merge(uint2 result,uint2 offer,float scale,uint random){
    if(offer.x==0u || (offer.x&TI_AT_FAR)!=0u)return result;
    float w=asfloat(offer.y)*scale;
    float total=asfloat(result.y)+w;
    float r=float(ti_at_hash(random)>>8u)*(1.0f/16777216.0f);
    return uint2(r*total<w?offer.x:result.x,asuint(total));
}
