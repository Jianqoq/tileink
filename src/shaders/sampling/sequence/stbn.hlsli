uint3 ti_blue(TiAddress a,uint i,uint3 jitter TI_STBN_ARG){
    uint2 tile=a.pixel>>5u;
    uint k=ti_pcg(ti_pcg(ti_pcg(ti_pcg(a.key^tile.x)^tile.y)^i)^(a.time_index>>5u));
    uint3 p=(uint3(a.pixel,a.time_index)+uint3(k,k>>5u,k>>10u))&31u;
    uint2 xy=uint2(p.x,p.y+32u*p.z);
    uint3 rank=uint3(TI_MASK_AT(xy).rgb*255.0f+0.5f);
    return (rank<<24u)|(jitter>>8u);
}
