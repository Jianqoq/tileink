#if TI_STAGE==3
int2 ti_neighbor(TiConfig c,uint2 p,uint i
#if TI_EXTRA
    ,TI_IMAGE pattern
#endif
){
    uint round_id=c.options.z;
    uint seed=ti_pcg(ti_pcg(c.region.w^c.options.x)^round_id);
#if TI_EXTRA
    int2 sign_xy=int2((seed&1u)?-1:1,(seed&2u)?-1:1);
    bool transpose_xy=(seed&4u)!=0u;
    int n=64-2*int(round_id);
    // Reduce before reflection so neither operand of % can be negative.
    // A broken reciprocal pair can otherwise leave one output unwritten
    // or give two threads ownership of the same pixel.
    int2 cell=int2((transpose_xy?p.yx:p)%uint(n));
    int2 uv=(n+cell*sign_xy+int2((seed>>4u)&4095u,(seed>>16u)&4095u))%n;
    uv.y+=int(round_id)*64;
    int2 delta=(int2(TI_LOAD(pattern,uv).xy*255.0f+0.5f)-128)*sign_xy;
    return int2(p)+(transpose_xy?delta.yx:delta);
#else
    uint k=ti_pcg(seed^i);
    int r=int(ceil(c.gates.w));
    uint span=uint(2*r+1);
    return int2(p)+int2(k%span,(k>>16u)%span)-r;
#endif
}
#endif
