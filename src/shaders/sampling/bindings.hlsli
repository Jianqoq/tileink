#ifdef __METAL_VERSION__
#define TI_IMAGE texture2d<float,access::read>
#define TI_LOAD(tex,at) tex.read(uint2(at))
#define TI_STORE(at,v) dst.write(v,uint2(at))
#define TI_RAW(i) raw_data[i]
#define TI_RAW_WORD(base,j) raw_data[(base)+((j)>>2u)][(j)&3u]
#define TI_F4 as_type<float4>
#define TI_BARRIER threadgroup_barrier(mem_flags::mem_threadgroup)
#else
#define TI_IMAGE Texture2D<float4>
#define TI_LOAD(tex,at) tex.Load(int3(at,0))
#define TI_STORE(at,v) dst[at]=v
#define TI_RAW(i) raw_data.Load4(16u*(i))
#define TI_RAW_WORD(base,j) raw_data.Load(16u*(base)+4u*(j))
#define TI_F4 asfloat
#define TI_BARRIER GroupMemoryBarrierWithGroupSync()
#endif

struct TiConfig {
    uint4 region;
    uint4 options;
    float4 rules;
    float4 gates;
    uint4 layout_info;
    uint4 features;
#if TI_HAS_SKY_ROTATION
    float4 sky_rotation; // unit quaternion from panorama to scene space
    uint4 sky_extent; // panorama width, height, marginal and conditional bucket counts
#endif
};
float ti_luma(float3 rgb){
    return rgb.x*0.2126f+rgb.y*0.7152f+rgb.z*0.0722f;
}
