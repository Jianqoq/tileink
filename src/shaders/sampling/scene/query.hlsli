#ifndef TI_MESH
#define TI_MESH(slot) mesh_buffers[NonUniformResourceIndex(slot)]
#endif
#if !HY_SOFTWARE
#define TI_HARDWARE 1
// SM 6.9 opts into micromaps per query. Older libraries use the PSO flag.
#if TI_DXR_REORDER
#define TI_RAY_QUERY(flags) RayQuery<flags, RAYQUERY_FLAG_ALLOW_OPACITY_MICROMAPS>
#else
#define TI_RAY_QUERY(flags) RayQuery<flags>
#endif
// A compound instance points to its first logical object. Geometry order
// matches the material/pose table. CLAS uses geometry IDs for triangles
// instead and never shares this layout.
#if TI_POSE_GROUPS
#define TI_CANDIDATE_OBJECT(q) ((q).CandidateInstanceID() + (q).CandidateGeometryIndex())
#define TI_COMMITTED_OBJECT(q) ((q).CommittedInstanceID() + (q).CommittedGeometryIndex())
#else
#define TI_CANDIDATE_OBJECT(q) (q).CandidateInstanceID()
#define TI_COMMITTED_OBJECT(q) (q).CommittedInstanceID()
#endif
// A CLAS reports its local primitive. The geometry index carries the
// original triangle base, also for alpha candidates and medium boundaries.
#if TI_CLUSTERED_BLAS
#define TI_CANDIDATE_TRIANGLE(q) ((q).CandidateGeometryIndex() + (q).CandidatePrimitiveIndex())
#define TI_COMMITTED_TRIANGLE(q) ((q).CommittedGeometryIndex() + (q).CommittedPrimitiveIndex())
#else
#define TI_CANDIDATE_TRIANGLE(q) (q).CandidatePrimitiveIndex()
#define TI_COMMITTED_TRIANGLE(q) (q).CommittedPrimitiveIndex()
#endif
#if TI_ORGANIZED_BLAS
uint2 ti_logical_hit(uint inst,uint geo,uint prim){
    const uint remapped=1u<<23u;
    if((inst&remapped)==0u)return uint2(inst,prim);
    return objects.Load2(8u*((inst&(remapped-1u))+geo))+uint2(0u,prim);
}
#undef TI_CANDIDATE_OBJECT
#undef TI_COMMITTED_OBJECT
#undef TI_CANDIDATE_TRIANGLE
#undef TI_COMMITTED_TRIANGLE
#define TI_CANDIDATE_ID(q) ti_logical_hit((q).CandidateInstanceID(),(q).CandidateGeometryIndex(),(q).CandidatePrimitiveIndex())
#define TI_COMMITTED_ID(q) ti_logical_hit((q).CommittedInstanceID(),(q).CommittedGeometryIndex(),(q).CommittedPrimitiveIndex())
#define TI_CANDIDATE_OBJECT(q) TI_CANDIDATE_ID(q).x
#define TI_COMMITTED_OBJECT(q) TI_COMMITTED_ID(q).x
#define TI_CANDIDATE_TRIANGLE(q) TI_CANDIDATE_ID(q).y
#define TI_COMMITTED_TRIANGLE(q) TI_COMMITTED_ID(q).y
#else
#define TI_CANDIDATE_ID(q) uint2(TI_CANDIDATE_OBJECT(q),TI_CANDIDATE_TRIANGLE(q))
#define TI_COMMITTED_ID(q) uint2(TI_COMMITTED_OBJECT(q),TI_COMMITTED_TRIANGLE(q))
#endif
#endif
// The private RAW layout omits velocity. Keep all hit fields at full precision.
#if TI_SURFACE_HITS
#define TI_POSITION_PLANE 2u
#else
#define TI_POSITION_PLANE 3u
#endif
// Triangle metadata addresses use the same primitive order as BLAS builds.
float4 ti_table(ByteAddressBuffer data,uint i){
    return asfloat(data.Load4(16u*i));
}
float3x4 ti_indexed_triangle(uint obj,uint prim,out float3 x,out float3 y,out float3 z,out uint3 ids){
    uint i=1u+obj*5u;
    float4 layout_info=ti_table(objects,i);
    uint slot=uint(layout_info.x)*3u;
#if TI_UNIFORM_POSE_STRIDE
    const uint stride=32;
#else
    uint stride=layout_info.w<0?(layout_info.w<-255?48u:32u):uint(layout_info.w);
#endif
    ids=TI_MESH(slot+1u).Load3(12u*prim);
    if(layout_info.w<0)slot+=2u;
#if TI_TRANSLATION_ONLY_GEOMETRY
    float3x4 world=float3x4(1,0,0,asfloat(objects.Load(16u*i+28u)),
                            0,1,0,asfloat(objects.Load(16u*i+44u)),
                            0,0,1,asfloat(objects.Load(16u*i+60u)));
#else
    float3x4 world=float3x4(ti_table(objects,i+1u),ti_table(objects,i+2u),ti_table(objects,i+3u));
#endif
    x=asfloat(TI_MESH(slot).Load3(stride*ids.x));
    y=asfloat(TI_MESH(slot).Load3(stride*ids.y));
    z=asfloat(TI_MESH(slot).Load3(stride*ids.z));
    return world;
}

float3x4 ti_local_triangle(uint obj,uint prim,out float3 x,out float3 y,out float3 z){
    uint3 ids;
    return ti_indexed_triangle(obj,prim,x,y,z,ids);
}

// Public callbacks interpolate three world positions, including translation.
void ti_triangle(uint obj,uint prim,out float3 a,out float3 b,out float3 c){
    float3 x,y,z;
    float3x4 world=ti_local_triangle(obj,prim,x,y,z);
#if TI_TRANSLATION_ONLY_GEOMETRY
    float3 translation=float3(world[0].w,world[1].w,world[2].w);
    a=x+translation;
    b=y+translation;
    c=z+translation;
#else
    a=mul(world,float4(x,1));
    b=mul(world,float4(y,1));
    c=mul(world,float4(z,1));
#endif
}

// For traversal and replay form edges before adding the world translation.
void ti_indexed_edges(uint obj,uint prim,out float3 a,out float3 e,out float3 f,out uint3 ids){
    float3 x,y,z;
    float3x4 world=ti_indexed_triangle(obj,prim,x,y,z,ids);
#if TI_ORDERED_MATH
    a=ti_rg_position(world,x);
    e=ti_rg_mul((float3x3)world,y-x);
    f=ti_rg_mul((float3x3)world,z-x);
#elif TI_TRANSLATION_ONLY_GEOMETRY
    a=x+float3(world[0].w,world[1].w,world[2].w);
    e=y-x;
    f=z-x;
#else
    a=mul(world,float4(x,1));
    e=mul((float3x3)world,y-x);
    f=mul((float3x3)world,z-x);
#endif
}

void ti_triangle_edges(uint obj,uint prim,out float3 a,out float3 e,out float3 f){
    uint3 ids;
    ti_indexed_edges(obj,prim,a,e,f,ids);
}

#ifdef TI_MASKS
float ti_alpha_map(uint tex,uint i,float2 uv){
    uint4 rect=uint4(ti_table(objects,i+1u)),blocks=uint4(ti_table(objects,i+4u));
#if TI_BLOCK_CUTOUTS
    // Only the tile origin and the in-block coordinates change across
    // the four neighbours. Keep the generic bilinear interpolation order.
    float2 pos=uv*rect.zw-0.5f;
    uint2 q=uint2(int2(floor(pos)))&(rect.zw-1u);
    uint2 adj=(q+1u)&(rect.zw-1u);
    float2 f=frac(pos);
    uint4 x=uint4(q.x,adj.x,q.x,adj.x);
    uint4 y=uint4(q.y,q.y,adj.y,adj.y);
    uint4 block=rect.y+(x>>2u)+(y>>2u)*((rect.z+3u)>>2u);
    x=(block&(blocks.z-1u))*4u+(x&3u);
    y=(block>>firstbithigh(blocks.z))*4u+(y&3u);
    float4 a;
    [unroll]for(uint k=0;k<4;k++)a[k]=opacity_maps[NonUniformResourceIndex(tex)].Load(int3(x[k],y[k],0)).a;
    return lerp(lerp(a.x,a.y,f.x),lerp(a.z,a.w,f.x),f.y);
#else
    return ti_sample_alpha(tex,rect,ti_table(objects,i+2u),ti_table(objects,i+3u),blocks,uv);
#endif
}
#endif

// Original attributes stay resident even when positions come from the pose stream.
#if !defined(__spirv__) && TI_SINGLE_CUTOUT && TI_LOCAL_CONE && !TI_ORGANIZED_BLAS
#define TI_INLINE_CORNERS 1
#define TI_CANDIDATE_UV(q) ,q.CandidateInstanceContributionToHitGroupIndex()
float ti_coverage(uint obj,uint prim,float2 bary,bool binary,uint corners){
#else
#define TI_CANDIDATE_UV(q)
float ti_coverage(uint obj,uint prim,float2 bary,bool binary){
#endif
#ifdef TI_OPAQUE_SCENE
    // No instance can reference a coverage record. Keep endpoint rejection
    // in the segment query, but remove the dependent material loads.
    return 1.0f;
#else
#if TI_INLINE_CORNERS
    // All masked instances have a nonzero corner code in this variant.
    if(corners==0u)return 1.0f;
#else
    uint row=1u+obj*5u;
    uint offset=asuint(ti_table(objects,row+4u).y)&0x7fffffffu;
    if(offset==0u)return 1.0f;
#endif
#if TI_SINGLE_CUTOUT || TI_POINT_CUTOUTS
    // All nonzero offsets refer to the same row. Fetch its parameters
    // independently of the candidate instance, keeping the cutoff dynamic.
    uint i=asuint(ti_table(objects,0u).z)+1u;
#else
    uint i=asuint(ti_table(objects,0u).z)+offset;
#endif
    float4 m=ti_table(objects,i);
#if !TI_PATTERNED_UV
    float4 layout_info=ti_table(objects,row);
#if TI_REPEAT_BILINEAR
    uint stride=uint(abs(layout_info.w))&255u;
    uint slot=uint(layout_info.x)*3u;
    uint3 ids=TI_MESH(slot+1u).Load3(12u*prim);
#endif
#endif
    float3 weights=float3(1.0f-bary.x-bary.y,bary);
    float opacity=m.x;
#if TI_REPEAT_BILINEAR
    float2 uv=0;
#if TI_PATTERNED_UV
    // Six corner bits per triangle, with the original barycentric operation order.
#if TI_INLINE_CORNERS
    uint pattern=corners>>(6u*(prim&3u));
#else
    uint pattern=asuint(ti_table(objects,row+4u).w)>>(6u*(prim&3u));
#endif
    [unroll]for(uint k=0;k<3;k++)
        uv+=weights[k]*float2((pattern>>uint2(2u*k,2u*k+1u))&1u);
#else
    [unroll]for(uint k=0;k<3;k++)
        uv+=weights[k]*asfloat(TI_MESH(slot).Load2(32u*ids[k]+24u));
#endif
#if TI_SINGLE_CUTOUT
    uint width,height;
    opacity_maps[0].GetDimensions(width,height);
    opacity*=ti_repeat_alpha(uint4(0,0,width,height),uv);
#else
    opacity*=ti_repeat_alpha(uint4(ti_table(objects,i+1u)),uv);
#endif
#else
#if TI_INDEXED_CUTOUTS
#if TI_STREAMED_CHARTS
    // A packed corner pattern is not an address. Branch on the scene header
    // before loading a chart, with the ordinary vertex path as the fallback.
    [branch] if(ti_table(objects,0u).w!=0.0f)
#endif
    {
        uint addr=asuint(ti_table(objects,0u).z)+asuint(ti_table(objects,row+4u).w);
        uint chart=(objects.Load(addr*16u+(prim>>1u)*4u)>>((prim&1u)*16u))&65535u;
        addr+=(uint(layout_info.y)+7u)/8u+2u*chart;
        // Match the vertex path's unrolled Load2 loop. Manually spelling out
        // the terms changes SPIR-V contraction at the cutoff boundary.
        float2 uv=0;
        [unroll]for(uint k=0;k<3;k++)uv+=weights[k]*asfloat(objects.Load2(addr*16u+8u*k));
#if TI_POINT_CUTOUTS
        if((uint(abs(layout_info.w))&255u)>32u)opacity*=weights.x+weights.y+weights.z;
        uint w,h;
        opacity_maps[0].GetDimensions(w,h);
        int2 q=clamp(int2(floor(uv*float2(w,h))),0,int2(w,h)-1);
        opacity*=opacity_maps[0].Load(int3(q,0)).a;
#else
        opacity*=ti_alpha_map(uint(m.z)-1u,i,uv);
#endif
    }
#if TI_STREAMED_CHARTS
    else
#endif
#endif
#if !TI_INDEXED_CUTOUTS || TI_STREAMED_CHARTS
    {
        uint stride=uint(abs(layout_info.w))&255u;
        uint slot=uint(layout_info.x)*3u;
        uint3 ids=TI_MESH(slot+1u).Load3(12u*prim);
        if(stride>32u){
            float alpha=0;
            [unroll]for(uint k=0;k<3;k++)alpha+=weights[k]*asfloat(TI_MESH(slot).Load(stride*ids[k]+60u));
            opacity*=alpha;
        }
#ifdef TI_MASKS
        if(m.z>0){
#if TI_BLOCK_CUTOUTS || TI_POINT_CUTOUTS
            const uint set_id=0u;
#else
            uint set_id=uint(ti_table(objects,i+3u).z);
#endif
            float2 uv=0;
            if(set_id==0u||stride>32u){
                uint addr=set_id==0u?24u:64u+8u*(set_id-1u);
                [unroll]for(uint j=0;j<3;j++)uv+=weights[j]*asfloat(TI_MESH(slot).Load2(stride*ids[j]+addr));
            }
#if TI_POINT_CUTOUTS
            uint w,h;
            opacity_maps[0].GetDimensions(w,h);
            int2 q=clamp(int2(floor(uv*float2(w,h))),0,int2(w,h)-1);
            opacity*=opacity_maps[0].Load(int3(q,0)).a;
#else
            opacity*=ti_alpha_map(uint(m.z)-1u,i,uv);
#endif
        }
#endif
    }
#endif
#endif
#if TI_SINGLE_CUTOUT || TI_POINT_CUTOUTS
    return opacity>=m.y ? 1.0f : 0.0f;
#else
    return !binary && m.w>0.0f ? saturate(opacity) : (opacity>=m.y ? 1.0f : 0.0f);
#endif
#endif
}

#if TI_INLINE_CORNERS
// Coverage outside ray traversal still gets the pattern from the object.
float ti_coverage(uint obj,uint prim,float2 bary,bool binary){
    uint4 material=asuint(ti_table(objects,5u+obj*5u));
    return ti_coverage(obj,prim,bary,binary,(material.y&0x7fffffffu)==0u?0u:material.w);
}
#endif
// The queued integrator has a complete set of surface attributes here.
// Only use hardware acceptance where shadow coverage is provably binary.
#if (TI_REUSE_GUIDES || (TI_SHARC && TI_FRAME_SEED)) && defined(TI_DIRECT_MASK) && !TI_REUSE_EDGES && (defined(TI_OPAQUE_SCENE) || TI_BLOCK_CUTOUTS)
#define TI_SURFACE_OFFSET 1
#elif TI_REUSE_GUIDES && !TI_REUSE_EDGES && TI_POINT_CUTOUTS && !defined(TI_NEE_EXCLUSIONS)
#define TI_SURFACE_OFFSET 1
#endif
// In an untextured raw path, segment lighting needs the committed distance
// and emitter MIS needs the primitive and barycentrics. Material evaluation
// can anchor the continuation hit with the vertices it already loads.
// Keep early geometry for differential propagation and guide consumers.
// See the Falcor LoadShadingData comparison in rough-glass-path-profile.md.
#if TI_FULL_PATH && (TI_LOCAL || TI_RAW_SINGLE_DISPATCH) && TI_STANDARD && TI_NO_MAPS && !TI_SIGNALS && !TI_RTXPT && \
    !TI_PREPARE_GUIDES && !TI_REUSE_GUIDES && !TI_GUIDE_SUFFIX && !TI_GUIDING && !TI_PHOTONS && \
    !TI_VCM && !TI_SHARC && !TI_POINT_PROGRAM && !TI_THIN_DIRECT && !TI_REUSE_EDGES && \
    !TI_ORDERED_MATH && !defined(TI_REORDER_HIT) && !defined(__spirv__)
#define TI_ANCHOR_IN_SHADING 1
#if !TI_SURFACE_ONLY && !TI_OPEN_ONLY
#define TI_SOLID_LAUNCH_BOUND 1
#endif
#endif
// DXIL can keep the first triangle live until attribute interpolation.
// On the single-dispatch SPIR-V path the extra live state costs more.
struct TiHit{
#if TI_SOLID_LAUNCH_BOUND
    bool launch_interior;
#endif
#if TI_SURFACE_OFFSET
    float normal_offset;
#endif
#if TI_STRATIFY_GLASS && !TI_ROUGH_BASE
    float longest_edge_sq;
#endif
#if TI_REUSE_EDGES
    uint3 vertices;
    float3 edge0,edge1;
#endif
    float3 position;
    float3 normal;
    float2 uv;
    float t;
    uint obj;
    uint prim;
};
// Only vertices with nonzero barycentric weight must be shared.
bool ti_shared(uint slot,uint3 ids,float3 b,uint prim){
    uint3 s=TI_MESH(slot).Load3(12u*prim);
    return (b.x<=2e-6f||any(ids.x==s))&&(b.y<=2e-6f||any(ids.y==s))&&(b.z<=2e-6f||any(ids.z==s));
}

#if defined(TI_PREFIX) && TI_PREFIX==4
// A grazing ray can travel many ULPs along a face while its normal
// displacement is still within rounding error. Check the departure
// plane, not ray length. Split normals and UVs can give a shared vertex
// different indices. Preserve genuine returns across a folded edge.
bool ti_off_plane(float3 n,float3 delta,float3 origin){
    float3 error=max(1.0f,abs(origin))*9.53674316e-7f;
    return abs(dot(n,delta))>dot(abs(n),error);
}
#if TI_FUSED_LOCAL && TI_DISTANT_PATH && TI_ORDERED_MATH
#define ti_plane_edges ti_rg_plane
#else
float3 ti_plane_edges(float3x3 m,float3 x,float3 y,float3 z){
#if TI_TRANSLATION_ONLY_GEOMETRY
    return cross(y-x,z-x);
#else
    return cross(mul(m,y-x),mul(m,z-x));
#endif
}
#endif
bool ti_split_edge(uint2 id,uint source,float3 delta,float3 origin){
    float3 a,b,c,x,y,z;
    float3x3 m=(float3x3)ti_local_triangle(id.x,source,x,y,z);
    float3 n=ti_plane_edges(m,x,y,z);
    if(ti_off_plane(n,delta,origin))return false;
    ti_local_triangle(id.x,id.y,a,b,c);
    uint matching=uint(all(a==x)||all(a==y)||all(a==z))+
                uint(all(b==x)||all(b==y)||all(b==z))+
                uint(all(c==x)||all(c==y)||all(c==z));
    if(matching==0u)return false;
    float3 dest=ti_plane_edges(m,a,b,c);
    return (dot(n,delta)>0)==(dot(dest,delta)>0);
}
#undef ti_plane_edges
// A zero departure plane means the caller did not already compute it.
// Always check shared positions and folds when the plane cannot exclude contact.
bool ti_source_edge(uint2 id,uint source,float3 delta,float3 origin,float3 departure){
    return !ti_off_plane(departure,delta,origin) && ti_split_edge(id,source,delta,origin);
}
#endif
// Test both endpoints against one candidate. A disconnected triangle must
// still block the ray even when both of its neighbours belong to the mesh.
bool ti_self(uint2 id,float2 uv,uint2 from_id,float3 delta,float3 origin,
             uint2 to_id,float3 tail,float3 target,float3 departure=0){
#if (TI_FUSED_LOCAL || TI_LOCAL_SUN_COLOR || TI_DISTANT_PATH) && TI_DISTANT
    // The sun/sky path has no mesh emitter at the far end. Never
    // ignore another face just because it belongs to the same instance.
    if(id.x!=from_id.x)return false;
    if(id.y==from_id.y)return true;
    return ti_source_edge(id,from_id.y,delta,origin,departure);
#else
    bool from=id.x==from_id.x, to=id.x==to_id.x;
    if(!from && !to)return false;
    if((from && id.y==from_id.y)||(to && id.y==to_id.y))return true;
#if defined(TI_PREFIX) && TI_PREFIX==4
    // Do not run the index-only test below on the source. An actual
    // exit at a sharply folded edge can be closer than one ULP.
    if(from){
        if(ti_source_edge(id,from_id.y,delta,origin,departure))return true;
        if(!to)return false;
        from=false;
    }
#endif
    float3 b=float3(1.0f-uv.x-uv.y,uv);
    if(min(b.x,min(b.y,b.z))>2e-6f)return false;
    uint slot=uint(ti_table(objects,1u+id.x*5u).x)*3u+1u;
    uint3 ids=TI_MESH(slot).Load3(12u*id.y);
    if(from)from=ti_shared(slot,ids,b,from_id.y);
    if(to)to=ti_shared(slot,ids,b,to_id.y);
    if(!from && !to)return false;
    // A long Y edge does not introduce a large X or Z roundoff.
    // Compare the actual segment displacement in each component, including
    // for non-unit rays. Only the interpolated edge contributes uncertainty.
    float3 start=max(1e-6f,8e-7f*abs(origin));
    float3 end=max(1e-6f,8e-7f*abs(target));
    if((from && all(abs(delta)<=start))||(to && all(abs(tail)<=end)))return true;
    float3 a,e,f;
    ti_triangle_edges(id.x,id.y,a,e,f);
    float3 edge=0;
    if(b.x>2e-6f && b.y>2e-6f)edge=e;
    if(b.x>2e-6f && b.z>2e-6f)edge=f;
    if(b.y>2e-6f && b.z>2e-6f)edge=e-f;
    float3 tolerance=8e-7f*abs(edge);
    return (from && all(abs(delta)<=max(start,tolerance)))||
           (to && all(abs(tail)<=max(end,tolerance)));
#endif
}
#ifndef TI_RESOLVE_AT_MATERIAL
#define TI_RESOLVE_AT_MATERIAL ((TI_LOCAL_CONE && TI_SINGLE_CUTOUT) || TI_DISTANT_PATH || TI_ANCHOR_IN_SHADING)
#endif
// The point-sampled open-surface path needs no hit plane until shading.
// Resolve it with the vertex attributes to avoid decoding the triangle twice.
#if TI_HIT_DRIVEN && (defined(__spirv__) || TI_UNIFORM_POSE_STRIDE || TI_OPEN_HIT)
#define TI_DEFER_HIT_PLANE 1
#endif
void ti_resolve_edges(inout TiHit h,float3 d,bool anchor,float3 a,float3 e,float3 f){
    // Re-anchor at the primitive. o + d*t can lie on the opposite side
    // after a long ray is rounded, especially at a tangent.
    if(anchor){
        precise float3 on_surface=a+(h.uv.x*e+h.uv.y*f);
        h.position=on_surface;
    }
    // Squaring a valid cross product can overflow even for an ordinary
    // unit triangle under a large affine scale. Preserve the common path.
    float3 area=cross(e,f);
    float norm2=dot(area,area);
    if(!(norm2>=1.17549435e-38f && isfinite(norm2))){
        e/=max(abs(e.x),max(abs(e.y),abs(e.z)));
        f/=max(abs(f.x),max(abs(f.y),abs(f.z)));
        area=cross(e,f);
        area/=max(abs(area.x),max(abs(area.y),abs(area.z)));
    }
    float3 n=normalize(area);
    h.normal=dot(n,d)>0.0f?-n:n;
}
void ti_resolve_geometry(inout TiHit h,float3 d,bool anchor){
    float3 a,e,f;
    ti_triangle_edges(h.obj,h.prim,a,e,f);
    ti_resolve_edges(h,d,anchor,a,e,f);
}
// An embedded reflector can meet the wall of the enclosing solid. If
// rounding puts the launch point on the far side, an inward ray reports
// that same wall as a second entrance. Only the current solid can have
// this contact. An outward crossing is a real exit even at t == 0.
bool ti_inward_contact(uint2 id,float3 o,float3 d,float t){
    float3 a,e,f;
    ti_triangle_edges(id.x,id.y,a,e,f);
    float3 area=cross(e,f);
    float slope=dot(area,d);
    return slope<0 && -slope*t<=dot(abs(area),abs(o))*2.38418579e-7f;
}
#if TI_THIN_DIRECT
struct TiShadowSheet {
    float exterior;
    float3 tint;
};
float3 ti_path_sheet_filter(uint2 id,float2 uv,float3 position,float3 direction,float distance,float exterior);
#elif HY_REAR_TRANSMISSION
struct TiShadowSheet {
    bool enabled;
    float3 tint;
};
TiShadowSheet ti_shadow_sheet(bool enabled) {
    TiShadowSheet sheet;
    sheet.enabled=enabled;
    sheet.tint=1;
    return sheet;
}
// The hybrid rear probe supplies the material evaluation for this hit.
float3 ti_shadow_sheet_filter(uint2 id,float2 uv,float3 position,float3 direction,float distance);
#endif
#if !HY_SOFTWARE
// Tileink builds triangle BLASes, including for posed cutouts. The flag
// only skips procedural AABBs. Proceed still exposes every non-opaque
// triangle for endpoint and coverage tests.
#if TI_LOCAL_SUN_COLOR || TI_LOCAL_SUN_SPLIT || \
    ((TI_DISTANT_PATH || HY_OPTICS || HY_GI_TRACE) && !defined(__spirv__))
#define TI_TRIANGLE_QUERY 1
#define TI_PRIMITIVE_FLAGS RAY_FLAG_SKIP_PROCEDURAL_PRIMITIVES
#else
#define TI_TRIANGLE_QUERY 0
#define TI_PRIMITIVE_FLAGS RAY_FLAG_NONE
#endif
void ti_query_segment(inout TI_RAY_QUERY(TI_PRIMITIVE_FLAGS) q, RayDesc ray,
                      uint mask,uint2 source,uint enclosing,float3 departure,bool any_blocker,uint2 target=~0u){
    float3 o=ray.Origin,d=ray.Direction;
#ifdef TI_OPAQUE_SCENE
    uint primary_flags=RAY_FLAG_FORCE_OPAQUE;
#else
    uint primary_flags=RAY_FLAG_NONE;
#endif
    uint flags=source.x==~0u && target.x==~0u?primary_flags:RAY_FLAG_FORCE_NON_OPAQUE;
    q.TraceRayInline(scene_as,flags|(any_blocker?RAY_FLAG_ACCEPT_FIRST_HIT_AND_END_SEARCH:0),mask,ray);
#if TI_HIT_QUEUE && TI_SURFACE_OFFSET && !defined(__spirv__) && !TI_OPEN_HIT
    // Closed media carry more contact state. The open path uses one loop.
    // A separated origin removes the departure test, never the alpha test.
    [branch]if(source.x==~0u && enclosing==~0u && target.x==~0u){
        while(q.Proceed()){
#if !TI_TRIANGLE_QUERY
            if(q.CandidateType()!=CANDIDATE_NON_OPAQUE_TRIANGLE)continue;
#endif
            uint2 id=uint2(TI_CANDIDATE_OBJECT(q),TI_CANDIDATE_TRIANGLE(q));
            if(ti_coverage(id.x,id.y,q.CandidateTriangleBarycentrics(),true TI_CANDIDATE_UV(q))>0.0f)q.CommitNonOpaqueTriangleHit();
        }
        return;
    }
#endif
    while(q.Proceed()){
#if !TI_TRIANGLE_QUERY
        if(q.CandidateType()!=CANDIDATE_NON_OPAQUE_TRIANGLE)continue;
#endif
        uint2 id=uint2(TI_CANDIDATE_OBJECT(q),TI_CANDIDATE_TRIANGLE(q));
        float2 uv=q.CandidateTriangleBarycentrics();
        // A new camera segment has no departure triangle. Keep all
        // endpoint and folded-edge checks on continuation rays.
        if(source.x!=~0u || target.x!=~0u){
            float t=q.CandidateTriangleRayT();
            float3 tail=target.x==~0u?0.0f:(ray.TMax-t)*d;
            float3 endpoint=target.x==~0u?o:o+ray.TMax*d;
            if(ti_self(id,uv,source,d*t,o,target,tail,endpoint,departure))continue;
        }
        if(enclosing!=~0u && id.x==enclosing && id.x!=source.x){
            if(ti_inward_contact(id,o,d,q.CandidateTriangleRayT()))continue;
        }
        if(ti_coverage(id.x,id.y,uv,true TI_CANDIDATE_UV(q))>0.0f)q.CommitNonOpaqueTriangleHit();
    }
}
bool ti_trace_from(float3 o,float3 d,float lo,float hi,uint mask,uint2 source,uint enclosing,out TiHit h,float3 departure=0,bool any_blocker=false,bool lens=false,uint2 target=~0u){
    h=(TiHit)0;
#ifdef TI_DIRECT_MASK
    // A scattered ray may not have a source primitive (e.g. volume).
    // Only the explicit camera entry requests lens visibility.
    mask=mask==0u?0u:(lens?TI_CAMERA_MASK:TI_SECONDARY_MASK);
#endif
    RayDesc ray;
    ray.Origin=o; ray.Direction=d; ray.TMin=lo; ray.TMax=hi;
#if TI_DISTANT_PATH && defined(TI_OPAQUE_SCENE) && (TI_FUSED_LOCAL)
    // Only camera rays can commit opaque triangles without inspecting
    // candidates. Keep their traversal flags constant on both backends.
    if(source.x==~0u && target.x==~0u){
        TI_RAY_QUERY(TI_PRIMITIVE_FLAGS | RAY_FLAG_FORCE_OPAQUE) primary;
        primary.TraceRayInline(scene_as,0u,mask,ray);
        primary.Proceed();
        if(primary.CommittedStatus()!=COMMITTED_TRIANGLE_HIT)return false;
        h.obj=TI_COMMITTED_OBJECT(primary);
        h.prim=TI_COMMITTED_TRIANGLE(primary);
        h.t=primary.CommittedRayT();
        h.uv=primary.CommittedTriangleBarycentrics();
        return true;
    }
#endif
#if TI_ANCHOR_IN_SHADING && defined(TI_OPAQUE_SCENE)
    // Raw opaque continuations have no emitter endpoint or alpha coverage.
    // Load candidate details only for the departure or enclosing solid.
    // Keep the same contact rules as ti_query_segment.
    if(!lens && !any_blocker && source.x!=~0u && target.x==~0u){
        TI_RAY_QUERY(RAY_FLAG_FORCE_NON_OPAQUE | RAY_FLAG_SKIP_PROCEDURAL_PRIMITIVES) solid;
        solid.TraceRayInline(scene_as,0u,mask,ray);
        while(solid.Proceed()){
            uint obj=TI_CANDIDATE_OBJECT(solid);
            if(obj==source.x){
                uint prim=TI_CANDIDATE_TRIANGLE(solid);
                if(prim==source.y)continue;
                if(ti_source_edge(uint2(obj,prim),source.y,d*solid.CandidateTriangleRayT(),o,departure))continue;
            }else if(obj==enclosing){
                uint prim=TI_CANDIDATE_TRIANGLE(solid);
                if(ti_inward_contact(uint2(obj,prim),o,d,solid.CandidateTriangleRayT()))continue;
            }
            solid.CommitNonOpaqueTriangleHit();
        }
        if(solid.CommittedStatus()!=COMMITTED_TRIANGLE_HIT)return false;
        h.obj=TI_COMMITTED_OBJECT(solid);
        h.prim=TI_COMMITTED_TRIANGLE(solid);
        h.t=solid.CommittedRayT();
        h.uv=solid.CommittedTriangleBarycentrics();
        return true;
    }
#endif
    TI_RAY_QUERY(TI_PRIMITIVE_FLAGS) q;
    ti_query_segment(q,ray,mask,source,enclosing,departure,any_blocker,target);
    if(q.CommittedStatus()!=COMMITTED_TRIANGLE_HIT)return false;
#if TI_FUSED_LOCAL || TI_DISTANT_PATH
    // The terminal visibility query only consumes the hit bit.
    if(any_blocker)return true;
#endif
    h.obj=TI_COMMITTED_OBJECT(q);
    h.prim=TI_COMMITTED_TRIANGLE(q);
    h.t=q.CommittedRayT();
#if !defined(TI_PREFIX) || TI_PREFIX!=4
    h.position=o+d*h.t;
#endif
    h.uv=q.CommittedTriangleBarycentrics();
    return true;
}
bool ti_closest_from(float3 o,float3 d,float lo,float hi,uint mask,uint2 source,out TiHit h,bool lens=false){
    if(!ti_trace_from(o,d,lo,hi,mask,source,~0u,h,0,false,lens))return false;
#if defined(TI_PREFIX) && TI_PREFIX==4
    ti_resolve_geometry(h,d,true);
#else
    ti_resolve_geometry(h,d,false);
#endif
    return true;
}

bool ti_closest(float3 o,float3 d,float lo,float hi,uint mask,out TiHit h){
    return ti_closest_from(o,d,lo,hi,mask,uint2(0xffffffffu,0xffffffffu),h,true);
}
// The endpoints are known triangles. Discard only those primitives instead of
// shortening the segment by a distance that can also discard thin blockers.
#if HY_REAR_TRANSMISSION || TI_THIN_DIRECT
float ti_trace_transmittance(float3 a,float3 v,float lo,float hi,uint2 from_id,uint2 to_id,uint mask,
                             float3 departure,bool scattering,bool direct_light,inout TiShadowSheet sheet){
#else
float ti_transmittance(float3 a,float3 v,float lo,float hi,uint2 from_id,uint2 to_id,uint mask,
                       float3 departure=0,bool scattering=false,bool direct_light=false){
#endif
    if(!(dot(v,v)>0.0f))return 0.0f;
    RayDesc ray;
    ray.Origin=a;ray.Direction=v;
#ifdef TI_DIRECT_MASK
    mask=mask==0u?0u:(direct_light?TI_DIRECT_MASK:TI_SECONDARY_MASK);
#endif
    ray.TMin=lo;ray.TMax=hi;
    // Candidate order is unspecified. Accumulate the product, committing
    // only at full occlusion. BLAS flags forbid duplicate primitive visits.
    // All triangles are exposed as candidates for the endpoint tests.
    // Opaque DXIL paths without thin-sheet shadows can return on the
    // first accepted blocker. No committed hit or continuation is needed.
    // See DXR's CommitNonOpaqueTriangleHit semantics and the rough-glass profile.
#if (TI_DISTANT_PATH || (TI_FULL_PATH && !TI_THIN_DIRECT)) && defined(TI_OPAQUE_SCENE) && !defined(__spirv__)
#define TI_BINARY_SEGMENT 1
#else
    float tr=1.0f;
#endif
    TI_RAY_QUERY(RAY_FLAG_FORCE_NON_OPAQUE | RAY_FLAG_ACCEPT_FIRST_HIT_AND_END_SEARCH | TI_PRIMITIVE_FLAGS) q;
    q.TraceRayInline(scene_as,RAY_FLAG_NONE,mask,ray);
    while(q.Proceed()){
#if !TI_TRIANGLE_QUERY
        if(q.CandidateType()==CANDIDATE_NON_OPAQUE_TRIANGLE)
#endif
        {
            uint obj=TI_CANDIDATE_OBJECT(q);
            float t=q.CandidateTriangleRayT();
            if(!scattering && (t<=lo||t>=hi))continue;
#if TI_NEE_EXCLUSIONS
            if(direct_light && (asuint(ti_table(objects,5u+obj*5u).y)&0x80000000u)!=0u)continue;
#endif
#if TI_BINARY_SEGMENT && TI_FULL_PATH && !TI_THIN_DIRECT
            // The endpoint tests cannot reject a hit on a third object.
            if(obj!=from_id.x && obj!=to_id.x)return 0.0f;
#endif
            uint2 id=uint2(obj,TI_CANDIDATE_TRIANGLE(q));
            float2 uv=q.CandidateTriangleBarycentrics();
            if(ti_self(id,uv,from_id,t*v,a,to_id,(hi-t)*v,a+hi*v,departure))continue;
#if TI_THIN_DIRECT
            if(sheet.exterior>0){
                sheet.tint*=ti_path_sheet_filter(id,uv,a+t*v,v,t,sheet.exterior);
                if(!any(sheet.tint>0))return 0;
                continue;
            }
#elif HY_REAR_TRANSMISSION
            if(sheet.enabled){
                sheet.tint*=ti_shadow_sheet_filter(id,uv,a+t*v,v,t);
                if(!any(sheet.tint>0))return 0;
                continue;
            }
#endif
#if TI_BINARY_SEGMENT
            return 0.0f;
#elif TI_BLOCK_CUTOUTS || (TI_POINT_CUTOUTS && HY_OPTICS && !defined(__spirv__))
            // The table proves these cutouts have binary coverage, so an
            // accepted blocker already determines the segment visibility.
            if(ti_coverage(id.x,id.y,uv,true)>0.0f)return 0.0f;
#elif TI_SINGLE_CUTOUT
            if(ti_coverage(id.x,id.y,uv,false TI_CANDIDATE_UV(q))>0.0f)q.CommitNonOpaqueTriangleHit();
#else
            tr*=1.0f-ti_coverage(id.x,id.y,uv,scattering);
            if(tr==0.0f)q.CommitNonOpaqueTriangleHit();
#endif
        }
    }
#if TI_BINARY_SEGMENT
    return 1.0f;
#else
    return q.CommittedStatus()==COMMITTED_NOTHING ? tr : 0.0f;
#endif
#undef TI_BINARY_SEGMENT
}
#if HY_REAR_TRANSMISSION || TI_THIN_DIRECT
float ti_transmittance(float3 a,float3 v,float lo,float hi,uint2 from_id,uint2 to_id,uint mask,
                       float3 departure=0,bool scattering=false,bool direct_light=false){
#if TI_THIN_DIRECT
    TiShadowSheet sheet=(TiShadowSheet)0;
#else
    TiShadowSheet sheet=ti_shadow_sheet(false);
#endif
    return ti_trace_transmittance(a,v,lo,hi,from_id,to_id,mask,departure,scattering,direct_light,sheet);
}
#endif
#if !TI_HIT_DRIVEN
#undef TI_PRIMITIVE_FLAGS
#undef TI_TRIANGLE_QUERY
#endif
#endif // !HY_SOFTWARE
