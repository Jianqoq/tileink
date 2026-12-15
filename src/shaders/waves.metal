#include <metal_stdlib>
using namespace metal;
#define MIX mix
#define IMAGE texture2d<float,access::read>
#define OUTPUT texture2d<float,access::write>
#define FETCH(img,p) img.read(uint2(p))
#define STORE(p,v) result_map.write(v,p)
#define REVERSE_BITS reverse_bits
#define SYNC_GROUP threadgroup_barrier(mem_flags::mem_threadgroup)
/* WAVES */
/* SWE */
/* COAST */
/* TRAINS */
void transform_row(uint2 p,float4 value,threadgroup float4* scratch,OUTPUT result_map){
    uint lane=p.x;
    /* FFT */
}
kernel void wave_rows(constant Wind& wind [[buffer(0)]],OUTPUT result_map [[texture(2)]],uint2 p [[thread_position_in_grid]]){
    threadgroup float4 scratch[256];
    transform_row(p,waves(p,wind),scratch,result_map);
}
kernel void wave_columns(IMAGE field [[texture(1)]],OUTPUT result_map [[texture(2)]],uint2 p [[thread_position_in_grid]]){
    threadgroup float4 scratch[256];
    transform_row(p,FETCH(field,p),scratch,result_map);
}
kernel void wave_surface(IMAGE previous [[texture(3)]],constant Wind& wind [[buffer(0)]],IMAGE field [[texture(1)]],OUTPUT result_map [[texture(2)]],uint2 p [[thread_position_in_grid]]){
    if(p.y<=1536u){STORE(p,sea_tile(field,previous,p,wind));}
}

kernel void train_tiles(constant Wind& wind [[buffer(0)]],OUTPUT result_map [[texture(2)]],uint2 p [[thread_position_in_grid]]){
    STORE(p,train_tile(p,wind));
}
kernel void train_field(constant Wind& wind [[buffer(0)]],IMAGE field [[texture(1)]],OUTPUT result_map [[texture(2)]],uint2 p [[thread_position_in_grid]]){
    STORE(p,dynamic_trains(field,p,wind));
}
