uint ti_morton_bits(uint v){
    v&=65535u;
    v=(v|(v<<8u))&0x00ff00ffu;
    v=(v|(v<<4u))&0x0f0f0f0fu;
    v=(v|(v<<2u))&0x33333333u;
    return (v|(v<<1u))&0x55555555u;
}
// Three finite-row GF(2) generators factored together (Z++, eq. 16).
uint3 ti_o2m3(uint v){
    uint off=((v>>1u)&0x45145145u)^((v<<1u)&0x8a28a28au);
    uint3 x=uint3(v,off^(v&0xb5eb5eb5u),off^(v&0x7ad7ad7au));
    x^=((x<<2u)&0xf3cf3cf3u)^((x<<3u)&0x41041041u);
    x^=(x<<4u)&0x3f03f03fu;
    x^=(x<<8u)&0x0fff000fu;
    return x^((x<<16u)&0x00ffffffu);
}
uint ti_z_key(TiAddress a){
    uint2 tile=a.pixel>>(16u-((a.block_bits+1u)>>1u));
    return ti_pcg(ti_pcg(a.key^tile.x)^tile.y);
}
uint ti_z_start(TiAddress a,uint key){
    uint z=ti_morton_bits(a.pixel.x)|(ti_morton_bits(a.pixel.y)<<1u);
    z=ti_scramble(z,key);
    uint f=a.time_index^((a.time_index&0xaaaaaaaau)<<1u);
    return (z^(z<<2u)^f)<<a.block_bits;
}
