// Specialize only the sequence in use. Constant triple and unused vector
// components are folded at the call site, including the third Sobol dimension.
uint3 ti_words(TiAddress a,uint i,bool triple TI_STBN_ARG){
    uint n=(a.time_index<<a.block_bits)|i;
#if TI_ALGORITHMS & 10
    if((a.sequence_id&1u)!=0u){
        uint shift=ti_pcg(a.key^a.time_index)&((1u<<a.block_bits)-1u);
#if TI_ALGORITHMS & 8
        if(a.sequence_id==3u){
            uint key=ti_z_key(a);
            uint v=TI_REVERSE(ti_z_start(a,key)|(i^shift));
            uint3 raw=triple?ti_o2m3(v):uint3(v,ti_pascal(v),0u);
            return ti_owen(raw,key);
        }
#endif
#if TI_ALGORITHMS & 2
        n^=shift;
        uint v=TI_REVERSE(n);
        return ti_owen(uint3(v,ti_pascal(v),triple?ti_sobol_z(n):0u),a.point_key);
#endif
    }
#endif
    uint3 bits=ti_random(n^ti_scrambles(a.point_key));
#if TI_ALGORITHMS & 4
    if(a.sequence_id==2u)bits=ti_blue(a,i,bits TI_STBN_USE);
#endif
    return bits;
}
float3 ti_draw(TiAddress a,uint i,bool triple TI_STBN_ARG){
    return ti_to_unit(ti_words(a,i,triple TI_STBN_USE));
}
