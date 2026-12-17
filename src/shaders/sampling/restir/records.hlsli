// The atlas is tiled in planes. Each key has an RGB/density plane and
// an exact signature plane. A zero length denotes missing support.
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
#if TI_GEOMETRY_POOL
    uint4 anchors; // first and last candidate slots, total primitives, rejection threshold
#endif
};
uint2 ti_plane(TiConfig c,uint2 p,uint n){
    uint columns=c.layout_info.x;
    return p+c.region.xy*uint2(n%columns,n/columns);
}
float ti_coin(TiConfig c,uint2 p,uint domain,uint draw_id){
    TiAddress a=ti_address(c.options.x,p,c.region.w,0u,domain,c.options.z,draw_id,0u);
    return ti_draw(a,0u,false).x;
}
float ti_luma(float3 rgb){
    return rgb.x*0.2126f+rgb.y*0.7152f+rgb.z*0.0722f;
}
bool ti_connect(TiConfig c,float4 e,float4 pdf,bool diffuse,float area,bool last,bool nee){
    if(c.options.y==1u||(last&&nee&&c.features.y!=0u))return true;
    if(pdf.z<c.rules.x)return false;
    if(c.features.x==0u)return pdf.w>=c.rules.x&&e.x>=c.rules.y*c.rules.y;
    float size_limit=c.rules.z*area;
    return e.x>=size_limit*pdf.x*e.z&&(last||diffuse||e.x>=size_limit*pdf.y*e.y);
}
struct TiPool {
#if TI_GEOMETRY_POOL
    uint2 endpoint;
#endif
#if TI_SPARSE
    float4 hit;
    float4 sig;
#endif
    float4 record; // one-based key, confidence, contribution weight, origin
    float4 color;  // marginalized RGB and age
};
TiPool ti_read_pool(TI_IMAGE img,uint2 p,uint height,bool fresh){
    TiPool x;
#if TI_GEOMETRY_POOL
    // The first two planes are the public record and estimated RGB.
    // An exact face address replaces the repeated scalar and unit factors.
    float4 meta=TI_LOAD(img,p+uint2(0,(fresh?1u:2u)*height));
    x.hit=float4(meta.xxx,1);
#if TI_GEOMETRY_POOL > 1
    uint tag=uint(meta.y);
    float edges=float(tag>>16u);
    x.sig=float4(edges,1u+2u*(tag&65535u),edges,edges);
#else
    x.sig=float4(1,meta.y,1,1);
#endif
    x.endpoint=uint2(meta.zw);
#elif TI_SPARSE
    x.hit=TI_LOAD(img,p+uint2(0,2u*height));
    x.sig=TI_LOAD(img,p+uint2(0,3u*height));
#endif
    x.record=TI_LOAD(img,p);
#if TI_GEOMETRY_POOL
    // A newly generated geometry reservoir has no history. Its exact
    // color is the scalar connection times the selected normalization.
    if(fresh)x.color=float4(x.hit.xyz*x.record.z,0);
    else
#endif
    x.color=TI_LOAD(img,p+uint2(0,height));
    return x;
}
TiPool ti_pool(TI_IMAGE img,uint2 p,uint height){
    return ti_read_pool(img,p,height,false);
}
#if TI_GEOMETRY_POOL
float4 ti_metadata(TiPool x){
#if TI_GEOMETRY_POOL > 1
    // All geometry paths terminate at an anchor (implicit NEE bit).
    // 8 length bits and 16 high key bits fit exactly in FP32, including
    // variable Enhanced lengths. The low 16 remain in the public record.
    float tag=float((uint(x.sig.z)<<16u)|(uint(x.sig.y)>>1u));
#else
    float tag=x.sig.y;
#endif
    return float4(x.hit[0],tag,x.endpoint);
}
#if TI_STAGE==1
#define TI_WRITE(p,x) TI_STORE(p,x.record); if(c.layout_info.y!=0u){TI_STORE((p)+uint2(0,c.region.y),x.color);} TI_STORE((p)+uint2(0,(c.layout_info.y==0u?1u:2u)*c.region.y),ti_metadata(x))
#else
#define TI_WRITE(p,x) TI_STORE(p,x.record); TI_STORE((p)+uint2(0,c.region.y),x.color); TI_STORE((p)+uint2(0,2u*c.region.y),ti_metadata(x))
#endif
#elif TI_SPARSE
#define TI_WRITE(p,x) TI_STORE(p,x.record); TI_STORE((p)+uint2(0,c.region.y),x.color); TI_STORE((p)+uint2(0,2u*c.region.y),x.hit); TI_STORE((p)+uint2(0,3u*c.region.y),x.sig)
#else
#define TI_WRITE(p,x) TI_STORE(p,x.record); TI_STORE((p)+uint2(0,c.region.y),x.color)
#endif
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
