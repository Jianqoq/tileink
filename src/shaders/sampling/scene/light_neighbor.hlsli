#if TI_STAGE==3
// Shift the lattice every round. Each cell independently reflects its
// pixel coordinates modulo the cell size. f(f(x))=x and odd X parity
// forbids fixed points, so one lane can write both ends without atomics.
int2 ti_light_neighbor(uint2 p,uint idx,uint round_id){
    uint seed=ti_pcg(ti_pcg(ti_pcg(settings.options.x)^settings.region.w)^round_id);
    float radius=asfloat(TI_RAW(1u)).z;
#if TI_EXTRA
    uint side=max(2u,2u*uint(0.5f*(radius*0.70710678f+1.0f)));
    uint2 span=uint2(side,radius<1.41421356f?1u:side);
    bool flip=(seed&1u)!=0u;
    uint2 grid=(flip?p.yx:p)+uint2(seed>>16u,seed&65535u)%span;
    uint2 cell=grid/span;
    uint bits=ti_pcg(ti_pcg(seed^cell.x)^cell.y);
    uint2 offset=uint2(bits|1u,bits>>16u)%span;
    uint2 uv=grid%span;
    int2 delta=int2((offset+span-uv)%span)-int2(uv);
    return int2(p)+(flip?delta.yx:delta);
#else
    uint k=ti_pcg(seed^idx);
    int r=int(ceil(radius));
    uint width=uint(2*r+1);
    return int2(p)+int2(k%width,(k>>16u)%width)-r;
#endif
}
#endif
