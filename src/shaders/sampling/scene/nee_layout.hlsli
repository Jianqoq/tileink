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
uint ti_at_signatures(){return ti_at_blocks()+((AT_LIGHTS+63u)/64u)*4u;}
uint ti_at_shapes(){return ti_at_signatures()+AT_LIGHTS*4u;}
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
