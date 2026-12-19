#ifdef __METAL_VERSION__
#define TI_IMAGE texture2d<float,access::read>
#define TI_LOAD(tex,at) tex.read(uint2(at))
#define TI_STORE(at,v) dst.write(v,uint2(at))
#define TI_RAW(i) raw_data[i]
#define TI_F4 as_type<float4>
#define TI_BARRIER threadgroup_barrier(mem_flags::mem_threadgroup)
#else
#define TI_IMAGE Texture2D<float4>
#define TI_LOAD(tex,at) tex.Load(int3(at,0))
#define TI_STORE(at,v) dst[at]=v
#define TI_RAW(i) raw_data.Load4(16u*(i))
#define TI_F4 asfloat
#define TI_BARRIER GroupMemoryBarrierWithGroupSync()
#endif

struct TiConfig {
    uint4 region; // extent, key count, frame
    uint4 options; // seed, strategy, round, history limit
    float4 rules; // roughness, distance, minimum footprint, defense
    float4 gates; // relative depth, cosine, exponent, radius
    uint4 layout_info; // atlas columns
    uint4 features; // footprint, forced NEE, alternate motion, marginalized RGB
#if TI_HAS_SKY_ROTATION
    float4 sky_rotation; // unit quaternion from panorama to scene space
    uint4 sky_extent; // panorama width, height, marginal and conditional bucket counts
#endif
#if TI_GEOMETRY_POOL
    uint4 anchors; // first and last candidate slots, total primitives, rejection threshold
#endif
};
float ti_luma(float3 rgb){
    return rgb.x*0.2126f+rgb.y*0.7152f+rgb.z*0.0722f;
}

// Shared by the feedback controller and reservoir reuse.
uint2 ti_plane(TiConfig c,uint2 p,uint n){
    uint columns=c.layout_info.x;
    return p+c.region.xy*uint2(n%columns,n/columns);
}
bool ti_gate(TiConfig c,TI_IMAGE a,TI_IMAGE b,uint2 p,int2 q){
    if(any(q<int2(0,0))||any(q>=int2(c.region.xy)))return false;
    // Sparse receiver planes are stacked vertically, independently of
    // the candidate bank dimensions. Dense atlases can have many columns.
#if TI_SPARSE
    uint2 offset=uint2(0,c.region.y);
#else
    uint2 offset=ti_plane(c,uint2(0,0),1u);
#endif
    float2 x=TI_LOAD(a,p+offset).xy;
    float2 y=TI_LOAD(b,uint2(q)+offset).xy;
    return all(x==y)&&ti_compatible(TI_LOAD(a,p),TI_LOAD(b,q),uint2(0,0),c.gates.xy);
}
