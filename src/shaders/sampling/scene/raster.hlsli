// One depth-tested primitive per pixel. Intersect only that triangle's
// plane to recover perspective-correct weights. Ambiguous edges and solid
// medium boundaries use hardware precision for the original camera ray.
#define TI_RASTER_VISIBILITY 1
void ti_raster_edges(inout TiHit hit,out float3 a,out float3 e,out float3 f){
    uint3 ids;
    ti_indexed_edges(hit.obj,hit.prim,a,e,f,ids);
#if TI_REUSE_EDGES
    hit.vertices=ids;
    hit.edge0=e;
    hit.edge1=f;
#endif
}
// A camera edge query must use the same anchor as the separate resolve.
// Continuation queries re-anchor at the triangle even for non-solids.
bool ti_raster_trace(float3 eye,float3 dir,float far_t,bool solid,out TiHit hit){
    if(!ti_trace_from(eye,dir,0,far_t,TI_RAW(8u).y,uint2(~0u,~0u),~0u,hit,0,false,true))return false;
    hit.position=eye+dir*hit.t;
    float3 a,e,f;
    ti_raster_edges(hit,a,e,f);
#if HY_SOFTWARE
    // D109. Match the software camera ray at visibility boundaries.
    ti_resolve_edges(hit,dir,true,a,e,f);
#else
    ti_resolve_edges(hit,dir,solid,a,e,f);
#endif
    return true;
}
uint ti_raster_id(uint2 p){
    uint4 bytes=uint4(round(TI_LOAD(raster_ids,p)*255.0f));
    return bytes.x|(bytes.y<<8u)|(bytes.z<<16u)|(bytes.w<<24u);
}
// Quantized coverage can put a pixel on the wrong side of a silhouette.
// At a convex edge, the exit primitive may even have valid barycentrics
// and round to the same depth as the entry. Resolve both sides of a
// visibility transition at the original sample, including background.
bool ti_raster_boundary(uint2 p,uint key){
    uint2 hi=settings.region.xy-1u;
    return ti_raster_id(uint2(max(p.x,1u)-1u,p.y))!=key
        || ti_raster_id(uint2(p.x,max(p.y,1u)-1u))!=key
        || ti_raster_id(min(p+uint2(1,0),hi))!=key
        || ti_raster_id(min(p+uint2(0,1),hi))!=key;
}
bool ti_raster_hit(uint2 p,float3 eye,float3 dir,float far_t,out TiHit hit){
    hit=(TiHit)0;
    uint key=ti_raster_id(p);
    // Raster depth resolved the front face. A volume needs the same
    // numerical boundary convention as the following hardware crossings.
    if(key==~0u)return ti_raster_trace(eye,dir,far_t,true,hit);
    if(ti_raster_boundary(p,key))return ti_raster_trace(eye,dir,far_t,false,hit);
    if(key==0u)return false;
    uint bits=settings.region.z;
    uint obj=(key>>bits)-1u;
    uint prim=key&((1u<<bits)-1u);
    if(obj>=uint(ti_table(objects,0u).x))return false;
    if(prim>=uint(ti_table(objects,1u+5u*obj).y))return false;
    hit.obj=obj;
    hit.prim=prim;
    float3 a,e,f;
    ti_raster_edges(hit,a,e,f);
    float3 normal=cross(e,f);
    float denom=dot(normal,dir);
    if(denom==0.0f || !isfinite(denom))return ti_raster_trace(eye,dir,far_t,false,hit);
    float3 delta=eye-a;
    float3 h=cross(dir,delta);
    float2 uv=float2(dot(h,f),-dot(h,e))/denom;
    // Raster edge ownership uses subpixel fixed-point. A covered centre
    // can land a fraction outside the FP32 triangle at a shared edge.
    // Snapping to the edge can cross a different glass boundary on
    // the reverse medium query. Resolve that ambiguity at the true centre.
    float t=-dot(normal,delta)/denom;
    if(!(t>=0 && t<=far_t && all(uv>=0) && uv.x+uv.y<=1))
        return ti_raster_trace(eye,dir,far_t,false,hit);
    hit.uv=uv;
    hit.t=max(0.0f,t);
#if HY_SOFTWARE
    ti_resolve_edges(hit,dir,true,a,e,f);
#else
    // Keep the same ray-space origin as hardware hits for propagation
    // through coincident boundaries. Barycentrics are for attributes.
    hit.position=eye+dir*t;
    hit.normal=normalize(denom>0?-normal:normal);
#endif
    return true;
}
