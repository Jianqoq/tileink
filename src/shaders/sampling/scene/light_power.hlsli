// Finite lights store radiant power. Directional lights use normal
// irradiance through unit area and no distance falloff.
float ti_flux(TI_IMAGE data,uint key){
    float4 rgb=TI_LOAD(data,ti_emitter_at(key,0));
    float4 edge=TI_LOAD(data,ti_emitter_at(key,3));
    float value=ti_luma(rgb.xyz*edge.w);
    const float pi=3.14159265359f;
    uint kind=uint(rgb.w);
    if(kind==1u)value*=4.0f*pi;
    if(kind==2u){
        float inner=TI_LOAD(data,ti_emitter_at(key,1)).w;
        float outer=TI_LOAD(data,ti_emitter_at(key,2)).w;
        value*=2.0f*pi*((1.0f-inner)+(inner-outer)/3.0f);
    }
    if(kind>=3u && kind<6u)value*=(kind==4u?0.5f:1.0f)*pi*length(cross(TI_LOAD(data,ti_emitter_at(key,2)).xyz,edge.xyz));
    return any(rgb.xyz>0.0f)?clamp(value,1e-12f,1e18f):0.0f;
}
uint ti_spread_light(uint v){
    v=(v|(v<<8u))&0x0f00fu;
    v=(v|(v<<4u))&0xc30c3u;
    return (v|(v<<2u))&0x49249u;
}
