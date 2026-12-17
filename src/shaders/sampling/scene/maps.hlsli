// Use the same filtering, channel transforms and graph evaluator as raster.
#define TI_MATERIAL 1
#define BLEND lerp
#define SAMPLE_IMAGE uint
#define READ(img,p) read_image(img,p)
#define HAS_BLOCKS 1
#define PAGES uint layer,
#define WITH_PAGES layer,
#define PAGE(x) layer
struct Varying {float4 uv01,uv23,dx01,dx23,dy01,dy23;};
float2 tex_derivative(float4 a,float4 b,float4 tr,float4 cfg){
    float2 d=cfg.xy*(cfg.z==0?a.xy:cfg.z==1?a.zw:cfg.z==2?b.xy:b.zw);
    return float2(tr.z*d.x-tr.w*d.y,tr.w*d.x+tr.z*d.y);
}
#ifdef TI_PATH_SURFACE
#define TI_ROWS(i) path_table.Load4(16u*(i))
#ifdef TI_PATH_IMAGES
#define TI_IMAGES path_maps
#endif
#else
#define TI_ROWS(i) TI_RAW(i)
#ifdef TI_MASKS
#define TI_IMAGES opacity_maps
#endif
#endif
float4 read_image(uint img,int2 at){
    if(img==0)return asfloat(TI_ROWS(1+at.y*TI_ROWS(0).x+at.x));
#ifdef TI_IMAGES
    return TI_IMAGES[NonUniformResourceIndex(img-1)].Load(int3(at,0));
#else
    return 1;
#endif
}
uint2 dimensions(uint img){
#ifdef TI_IMAGES
    uint w,h;
    TI_IMAGES[NonUniformResourceIndex(img-1)].GetDimensions(w,h);
    return uint2(w,h);
#else
    return 1;
#endif
}
