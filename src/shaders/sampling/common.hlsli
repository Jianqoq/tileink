// Shared by HLSL and Metal. These macros only bridge differences in resource
// parameters and intrinsics. Sample functions below do not access frame history.
#ifdef __METAL_VERSION__
#define TI_REVERSE reverse_bits
#define TI_FIRST ctz
#define TI_BITCAST as_type<uint>
#define TI_FLOAT as_type<float>
#define TI_FRAC fract
#define TI_CST constant
#else
#define TI_REVERSE reversebits
#define TI_FIRST firstbitlow
#define TI_BITCAST asuint
#define TI_FLOAT asfloat
#define TI_FRAC frac
#define TI_CST static const
#endif
#if TI_ALGORITHMS & 4
#ifdef __METAL_VERSION__
#define TI_STBN_ARG , texture2d<float,access::read> ti_mask
#define TI_MASK_AT(p) ti_mask.read(p)
#else
#define TI_STBN_ARG , Texture2D<float4> ti_mask
#define TI_MASK_AT(p) ti_mask.Load(int3(p,0))
#endif
#define TI_STBN_USE ,ti_mask
#else
#define TI_STBN_ARG
#define TI_STBN_USE
#endif
struct TiAddress {
    uint sequence_id;
    uint2 pixel;
    uint time_index;
    uint block_bits;
    uint key;
    uint point_key;
};
float ti_unit(uint u){return float(u>>8u)*(1.0f/16777216.0f);}
uint ti_pascal(uint v){
    v^=(v<<1u)&0xaaaaaaaau;
    v^=(v<<2u)&0xccccccccu;
    v^=(v<<4u)&0xf0f0f0f0u;
    v^=(v<<8u)&0xff00ff00u;
    return v^((v<<16u)&0xffff0000u);
}
// PCG permutation, O'Neill and Jarzynski & Olano (A25 in the research credits).
uint ti_pcg(uint key){
    uint s=key*747796405u+2891336453u;
    uint v=(s^(s>>(4u+(s>>28u))))*277803737u;
    return v^(v>>22u);
}
TiAddress ti_address(uint seed,uint2 pixel,uint frame,uint bits,uint domain,uint bounce,uint dim,uint routes){
    TiAddress a;
#if (TI_ALGORITHMS & (TI_ALGORITHMS-1)) == 0
    a.sequence_id=TI_FIRST(uint(TI_ALGORITHMS));
#else
    a.sequence_id=(routes>>(2u*domain))&3u;
#endif
    a.pixel=pixel;
    a.time_index=frame;
    a.block_bits=bits;
    uint epoch=(frame>>16u)>>(16u-bits);
    a.key=ti_pcg(ti_pcg(ti_pcg(ti_pcg(seed^epoch)^domain)^bounce)^dim);
    a.point_key=ti_pcg(ti_pcg(a.key^pixel.x)^pixel.y);
    return a;
}
uint3 ti_scrambles(uint key){
    return uint3(ti_pcg(key),ti_pcg(key^0x9e3779b9u),ti_pcg(key^0x3c6ef372u));
}
uint3 ti_random(uint3 keys){
    return uint3(ti_pcg(keys.x),ti_pcg(keys.y),ti_pcg(keys.z));
}
float3 ti_to_unit(uint3 a){return float3(a>>8u)*(1.0f/16777216.0f);}
