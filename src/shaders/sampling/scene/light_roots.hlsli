// All lower roots are complete before this dispatch.
uint base=settings.region.w,pages=1u,page=0u;
for(uint i=lane;i<base;i+=64u){
    lows[i]=dst[ti_node_at(base+i,0)];
    highs[i]=dst[ti_node_at(base+i,1)];
}
TI_BARRIER;
