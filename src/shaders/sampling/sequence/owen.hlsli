uint ti_scramble(uint x,uint key){
    uint v=TI_REVERSE(x)+key;
    v^=v*0x6c50b47cu;
    v^=v*0xb82f1e52u;
    v^=v*0xc7afe638u;
    v^=v*0x8d22f6e6u;
    return TI_REVERSE(v);
}
uint3 ti_owen(uint3 v,uint key){
    uint3 k=ti_scrambles(key);
    return uint3(ti_scramble(v.x,k.x),ti_scramble(v.y,k.y),ti_scramble(v.z,k.z));
}
