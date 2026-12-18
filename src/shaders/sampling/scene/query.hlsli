#define TI_HARDWARE 1
// Triangle metadata addresses use the same primitive order as BLAS builds.
float4 ti_table(ByteAddressBuffer data,uint i){
    return asfloat(data.Load4(16u*i));
}
float3x4 ti_local_triangle(uint obj,uint prim,out float3 x,out float3 y,out float3 z){
    uint i=1u+obj*5u;
    float4 layout_info=ti_table(objects,i);
    uint slot=uint(layout_info.x)*3u;
    uint stride=layout_info.w<0?48u:uint(layout_info.w);
    uint3 ids=mesh_buffers[NonUniformResourceIndex(slot+1u)].Load3(12u*prim);
    if(layout_info.w<0)slot+=2u;
    float3x4 world=float3x4(ti_table(objects,i+1u),ti_table(objects,i+2u),ti_table(objects,i+3u));
    x=asfloat(mesh_buffers[NonUniformResourceIndex(slot)].Load3(stride*ids.x));
    y=asfloat(mesh_buffers[NonUniformResourceIndex(slot)].Load3(stride*ids.y));
    z=asfloat(mesh_buffers[NonUniformResourceIndex(slot)].Load3(stride*ids.z));
    return world;
}

// Public callbacks interpolate three world positions, including translation.
void ti_triangle(uint obj,uint prim,out float3 a,out float3 b,out float3 c){
    float3 x,y,z;
    float3x4 world=ti_local_triangle(obj,prim,x,y,z);
    a=mul(world,float4(x,1));
    b=mul(world,float4(y,1));
    c=mul(world,float4(z,1));
}

// For traversal and replay form edges before adding the world translation.
void ti_triangle_edges(uint obj,uint prim,out float3 a,out float3 e,out float3 f){
    float3 x,y,z;
    float3x4 world=ti_local_triangle(obj,prim,x,y,z);
    a=mul(world,float4(x,1));
    e=mul((float3x3)world,y-x);
    f=mul((float3x3)world,z-x);
}

#ifdef TI_MASKS
int ti_wrap(int i,int n,uint mode){
    if(mode==0u)return clamp(i,0,n-1);
    int period=mode==1u?n:2*n;
    int x=i-period*int(floor(float(i)/float(period)));
    return x<n?x:period-1-x;
}
float ti_alpha_texel(uint tex,uint4 rect,uint4 blocks,int2 p,uint mode){
    uint2 uv=uint2(ti_wrap(p.x,int(rect.z),mode%3u),ti_wrap(p.y,int(rect.w),(mode/3u)%3u));
    uint2 xy;
    if(rect.x<16384u){
        uint w,h;
        opacity_maps[NonUniformResourceIndex(tex)].GetDimensions(w,h);
        uint x=rect.x+uv.x+uv.y*rect.z;
        xy=uint2(x%w,x/w+rect.y);
    }else{
        uint index=rect.y+uv.x/blocks.x+(uv.y/blocks.y)*((rect.z+blocks.x-1u)/blocks.x);
        xy=uint2(index%blocks.z,index/blocks.z)*blocks.xy+uv%blocks.xy;
    }
    return opacity_maps[NonUniformResourceIndex(tex)].Load(int3(xy,0)).a;
}
float ti_alpha_map(uint tex,uint i,float2 uv){
    uint4 rect=uint4(ti_table(objects,i+1u));
    float4 tr=ti_table(objects,i+2u);
    float4 scale=ti_table(objects,i+3u);
    uint4 blocks=uint4(ti_table(objects,i+4u));
    uv*=scale.xy;
    uv=tr.xy+float2(tr.z*uv.x-tr.w*uv.y,tr.w*uv.x+tr.z*uv.y);
    uint mode=uint(scale.w);
    float2 p=uv*rect.zw;
    if((mode/9u)%2u!=0)return ti_alpha_texel(tex,rect,blocks,int2(floor(p)),mode);
    p-=0.5f;
    int2 q=int2(floor(p));
    float2 t=frac(p);
    return lerp(lerp(ti_alpha_texel(tex,rect,blocks,q,mode),ti_alpha_texel(tex,rect,blocks,q+int2(1,0),mode),t.x),
                lerp(ti_alpha_texel(tex,rect,blocks,q+int2(0,1),mode),ti_alpha_texel(tex,rect,blocks,q+1,mode),t.x),t.y);
}
#endif

// Original attributes stay resident even when positions come from the pose stream.
float ti_coverage(uint obj,uint prim,float2 bary,bool binary){
#ifdef TI_OPAQUE_SCENE
    // No instance can reference a coverage record. Keep endpoint rejection
    // in the segment query, but remove the dependent material loads.
    return 1.0f;
#else
    uint row=1u+obj*5u;
    uint offset=asuint(ti_table(objects,row+4u).y);
    if(offset==0u)return 1.0f;
    uint i=asuint(ti_table(objects,0u).z)+offset;
    float4 m=ti_table(objects,i);
    float4 layout_info=ti_table(objects,row);
    uint stride=uint(abs(layout_info.w));
    uint slot=uint(layout_info.x)*3u;
    uint3 ids=mesh_buffers[NonUniformResourceIndex(slot+1u)].Load3(12u*prim);
    float3 weights=float3(1.0f-bary.x-bary.y,bary);
    float opacity=m.x;
    if(stride>32u){
        float alpha=0;
        [unroll]for(uint k=0;k<3;k++)alpha+=weights[k]*asfloat(mesh_buffers[NonUniformResourceIndex(slot)].Load(stride*ids[k]+60u));
        opacity*=alpha;
    }
#ifdef TI_MASKS
    if(m.z>0){
        uint set_id=uint(ti_table(objects,i+3u).z);
        float2 uv=0;
        if(set_id==0u||stride>32u){
            uint addr=set_id==0u?24u:64u+8u*(set_id-1u);
            [unroll]for(uint j=0;j<3;j++)uv+=weights[j]*asfloat(mesh_buffers[NonUniformResourceIndex(slot)].Load2(stride*ids[j]+addr));
        }
        opacity*=ti_alpha_map(uint(m.z)-1u,i,uv);
    }
#endif
    return !binary && m.w>0.0f ? saturate(opacity) : (opacity>=m.y ? 1.0f : 0.0f);
#endif
}

struct TiHit{
    float3 position;
    float3 normal;
    float2 uv;
    float t;
    uint obj;
    uint prim;
};
// Only vertices with nonzero barycentric weight must be shared.
bool ti_shared(uint slot,uint3 ids,float3 b,uint prim){
    uint3 s=mesh_buffers[NonUniformResourceIndex(slot)].Load3(12u*prim);
    return (b.x<=2e-6f||any(ids.x==s))&&(b.y<=2e-6f||any(ids.y==s))&&(b.z<=2e-6f||any(ids.z==s));
}

#if defined(TI_PREFIX) && TI_PREFIX==4
// A grazing ray can travel many ULPs along a face while its normal
// displacement is still within rounding error. Check the departure
// plane, not ray length. Split normals and UVs can give a shared vertex
// different indices. Preserve genuine returns across a folded edge.
bool ti_split_edge(uint2 id,uint source,float3 delta,float3 origin){
    float3 a,b,c,x,y,z;
    float3x3 m=(float3x3)ti_local_triangle(id.x,source,x,y,z);
    float3 n=cross(mul(m,y-x),mul(m,z-x));
    float3 error=max(1.0f,abs(origin))*9.53674316e-7f;
    if(abs(dot(n,delta))>dot(abs(n),error))return false;
    ti_local_triangle(id.x,id.y,a,b,c);
    uint matching=uint(all(a==x)||all(a==y)||all(a==z))+
                uint(all(b==x)||all(b==y)||all(b==z))+
                uint(all(c==x)||all(c==y)||all(c==z));
    if(matching==0u)return false;
    float3 dest=cross(mul(m,b-a),mul(m,c-a));
    return (dot(n,delta)>0)==(dot(dest,delta)>0);
}
#endif
// Test both endpoints against one candidate. A disconnected triangle must
// still block the ray even when both of its neighbours belong to the mesh.
bool ti_self(uint2 id,float2 uv,uint2 from_id,float3 delta,float3 origin,
             uint2 to_id,float3 tail,float3 target){
    bool from=id.x==from_id.x, to=id.x==to_id.x;
    if(!from && !to)return false;
    if((from && id.y==from_id.y)||(to && id.y==to_id.y))return true;
#if defined(TI_PREFIX) && TI_PREFIX==4
    // Do not run the index-only test below on the source. An actual
    // exit at a sharply folded edge can be closer than one ULP.
    if(from){
        if(ti_split_edge(id,from_id.y,delta,origin))return true;
        if(!to)return false;
        from=false;
    }
#endif
    float3 b=float3(1.0f-uv.x-uv.y,uv);
    if(min(b.x,min(b.y,b.z))>2e-6f)return false;
    uint slot=uint(ti_table(objects,1u+id.x*5u).x)*3u+1u;
    uint3 ids=mesh_buffers[NonUniformResourceIndex(slot)].Load3(12u*id.y);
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
}
// Reconstruct from the committed triangle in exactly one place. A queued
// hit may defer this until shading without re-tracing or storing a normal.
void ti_resolve_geometry(inout TiHit h,float3 d,bool anchor){
    float3 a,e,f;
    ti_triangle_edges(h.obj,h.prim,a,e,f);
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
bool ti_trace_from(float3 o,float3 d,float lo,float hi,uint mask,uint2 source,uint enclosing,out TiHit h){
    h=(TiHit)0;
    RayDesc ray;
    ray.Origin=o; ray.Direction=d; ray.TMin=lo; ray.TMax=hi;
    RayQuery<RAY_FLAG_NONE> q;
#ifdef TI_OPAQUE_SCENE
    uint primary_flags=RAY_FLAG_FORCE_OPAQUE;
#else
    uint primary_flags=RAY_FLAG_NONE;
#endif
    q.TraceRayInline(scene_as,source.x==0xffffffffu?primary_flags:RAY_FLAG_FORCE_NON_OPAQUE,mask,ray);
    while(q.Proceed()){
        if(q.CandidateType()!=CANDIDATE_NON_OPAQUE_TRIANGLE)continue;
        uint2 id=uint2(q.CandidateInstanceID(),q.CandidatePrimitiveIndex());
        float2 uv=q.CandidateTriangleBarycentrics();
        if(ti_self(id,uv,source,d*q.CandidateTriangleRayT(),o,uint2(~0u,~0u),0.0f,o))continue;
        if(enclosing!=~0u && id.x==enclosing && id.x!=source.x){
            if(ti_inward_contact(id,o,d,q.CandidateTriangleRayT()))continue;
        }
        if(ti_coverage(id.x,id.y,uv,true)>0.0f)q.CommitNonOpaqueTriangleHit();
    }
    if(q.CommittedStatus()!=COMMITTED_TRIANGLE_HIT)return false;
    h.obj=q.CommittedInstanceID();
    h.prim=q.CommittedPrimitiveIndex();
    h.t=q.CommittedRayT();
#if !defined(TI_PREFIX) || TI_PREFIX!=4
    h.position=o+d*h.t;
#endif
    h.uv=q.CommittedTriangleBarycentrics();
    return true;
}
bool ti_closest_from(float3 o,float3 d,float lo,float hi,uint mask,uint2 source,out TiHit h){
    if(!ti_trace_from(o,d,lo,hi,mask,source,~0u,h))return false;
#if defined(TI_PREFIX) && TI_PREFIX==4
    ti_resolve_geometry(h,d,true);
#else
    ti_resolve_geometry(h,d,false);
#endif
    return true;
}

bool ti_closest(float3 o,float3 d,float lo,float hi,uint mask,out TiHit h){
    return ti_closest_from(o,d,lo,hi,mask,uint2(0xffffffffu,0xffffffffu),h);
}
// The endpoints are known triangles. Discard only those primitives instead of
// shortening the segment by a distance that can also discard thin blockers.
float ti_transmittance(float3 a,float3 v,float lo,float hi,uint2 from_id,uint2 to_id,uint mask){
    if(!(dot(v,v)>0.0f))return 0.0f;
    RayDesc ray;
    ray.Origin=a;ray.Direction=v;
    ray.TMin=lo;ray.TMax=hi;
    // Candidate order is unspecified. Accumulate the product, committing
    // only at full occlusion. BLAS flags forbid duplicate primitive visits.
    float tr=1.0f;
    RayQuery<RAY_FLAG_FORCE_NON_OPAQUE | RAY_FLAG_ACCEPT_FIRST_HIT_AND_END_SEARCH> q;
    q.TraceRayInline(scene_as,RAY_FLAG_NONE,mask,ray);
    while(q.Proceed()){
        if(q.CandidateType()==CANDIDATE_NON_OPAQUE_TRIANGLE){
            uint2 id=uint2(q.CandidateInstanceID(),q.CandidatePrimitiveIndex());
            float t=q.CandidateTriangleRayT();
            if(t<=lo||t>=hi)continue;
            float2 uv=q.CandidateTriangleBarycentrics();
            if(ti_self(id,uv,from_id,t*v,a,to_id,(hi-t)*v,a+hi*v))continue;
            tr*=1.0f-ti_coverage(id.x,id.y,uv,false);
            if(tr==0.0f)q.CommitNonOpaqueTriangleHit();
        }
    }
    return q.CommittedStatus()==COMMITTED_NOTHING ? tr : 0.0f;
}
