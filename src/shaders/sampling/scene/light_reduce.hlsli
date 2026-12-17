for(uint width=base/2u; width>0u; width>>=1u){
    uint gap=base/(width*2u);
    for(uint k=lane;k<width;k+=64u){
        uint i=k*gap*2u,j=i+gap;
        float4 lower=float4(min(lows[i].xyz,lows[j].xyz),lows[i].w+lows[j].w);
        float4 upper=float4(max(highs[i].xyz,highs[j].xyz),highs[i].w+highs[j].w);
        lows[i]=lower;
        highs[i]=upper;
        TI_STORE(ti_node_at((pages+page)*width+k,0),lower);
        TI_STORE(ti_node_at((pages+page)*width+k,1),upper);
    }
    TI_BARRIER;
}
}
