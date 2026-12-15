#define MIX lerp
#define IMAGE Texture2D<float4>
#define FETCH(img,p) img.Load(int3(p,0))
#define STORE(p,v) result_map[p]=v
#define REVERSE_BITS reversebits
#define SYNC_GROUP GroupMemoryBarrierWithGroupSync()
/* WAVES */
/* SWE */
/* COAST */
/* TRAINS */
ConstantBuffer<Wind> wind : register(b0);
IMAGE field : register(t1);
IMAGE previous : register(t3);
#ifdef __spirv__
[[vk::image_format("rgba32f")]]
#endif
RWTexture2D<float4> result_map : register(u2);
groupshared float4 scratch[256];
void transform_row(uint2 p,float4 value){
    uint lane=p.x;
    /* FFT */
}
[numthreads(256,1,1)]
void wave_rows(uint2 p:SV_DispatchThreadID){transform_row(p,waves(p,wind));}
[numthreads(256,1,1)]
void wave_columns(uint2 p:SV_DispatchThreadID){transform_row(p,FETCH(field,p));}
[numthreads(8,8,1)]
void wave_surface(uint2 p:SV_DispatchThreadID){if(p.y<=1536u){STORE(p,sea_tile(field,previous,p,wind));}}

[numthreads(8,8,1)]
void train_tiles(uint2 p:SV_DispatchThreadID){STORE(p,train_tile(p,wind));}
[numthreads(8,8,1)]
void train_field(uint2 p:SV_DispatchThreadID){STORE(p,dynamic_trains(field,p,wind));}
