// Byte offsets within one frame. Rear storage is scratch for the global
// distribution. Only the front (pixels, local lists and votes) survives.
uint ti_at_pixel(uint2 p){return (p.x+p.y*AT_SIZE.x)*20u;}
uint ti_at_tiles(){return AT_SIZE.x*AT_SIZE.y*20u;}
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
uint ti_at_proxies(){return ti_at_blocks()+((AT_LIGHTS+63u)/64u)*4u;}
