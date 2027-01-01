#ifdef TI_POINT_REFLECTION
// Both queue formats have the same two spare bits. No extra payload rows.
static const uint ti_reflected=1u<<14;
static const uint ti_indirect=1u<<15;
static const uint ti_image_mask=ti_reflected|ti_indirect;
#endif
// RGB approximation of wavelength-dependent refraction (D97).
// Always evaluate the same band on entry and exit. Green is the
// reference direction used by single-valued reconstruction guides.
float ti_band_ior(float eta,float spread,uint band) {
    // Negative codes encode -(nF-nC), with eta measured at the d line.
    // First moment of 1/lambda^2 per linear sRGB channel under D65,
    // normalized to the F-C span. See spectral-calibration.md (D100).
    const float3 cauchy=float3(-0.277926f,0.247898f,1.149319f);
    float delta=spread<0 ? -spread*cauchy[band] : (float(band)-1.f)*spread;
    return max(1.f,eta+delta);
}
// Nested closed volumes are identified by the live instance, never by
// material ID (two nested shells may share a material). No mutation at TIR.
struct TiMedia {
#if TI_POINT_PROGRAM
    uint region;
#ifdef TI_POINT_REFLECTION
    uint image;
#endif
#endif
#if TI_SINGLE_SOLID
    uint ids[1];
    float indices[1];
#else
    uint ids[8];
#if HY_COMPACT_MEDIA
    float current_ior;
#else
    float indices[8];
#endif
#endif
    uint depth;
    float exterior;
};
TiMedia ti_media(float exterior){
    TiMedia m=(TiMedia)0;
    m.exterior=exterior;
    return m;
}
// A mesh may contain overlapping shells of the same medium. Keep the
// winding depth across queries, even when the one-instance specialization
// needs only a single physical (instance, IOR) pair.
uint ti_media_entries(uint depth){
#if TI_SINGLE_SOLID
    return min(depth,1u);
#else
    return depth;
#endif
}
uint ti_media_top(uint depth){
#if TI_HIT_QUEUE || HY_COMPACT_MEDIA
    return 0u;
#else
    return max(1u,ti_media_entries(depth))-1u;
#endif
}
#if TI_HIT_QUEUE || HY_COMPACT_MEDIA
// Hit shaders need the current instance on every segment. Keep it in
// slot zero so the common read does not index eight live IDs by depth.
// Both insertion sites check capacity before calling this helper.
void ti_push_instance(inout TiMedia m,uint id){
    [unroll]for(uint i=7u;i>0u;i--)m.ids[i]=m.ids[i-1u];
    m.ids[0]=id;
    m.depth++;
}
#endif
#if HY_COMPACT_MEDIA
float ti_compact_ior(uint object_id){
    uint row=objects.Load(88u+80u*object_id);
    return max(1.0f,read_image(0,int2(3,row)).z);
}
#endif
#if TI_HIT_QUEUE
float ti_stack_ior(TiMedia m,uint i){
    // can_queue_rays requires core maps. These cannot change the palette
    // IOR, so the instance alone identifies it, including after a buried exit.
    uint row=objects.Load(88u+80u*m.ids[i]);
    return max(1.0f,read_image(0,int2(3,row)).z);
}
#else
// Index the local array directly, without passing a second copy of TiMedia.
#define ti_stack_ior(stack,slot) stack.indices[slot]
#endif
float ti_current_ior(TiMedia m){
#if HY_COMPACT_MEDIA
    return m.depth>0u?m.current_ior:m.exterior;
#else
    return m.depth>0u?ti_stack_ior(m,ti_media_top(m.depth)):m.exterior;
#endif
}
// See pbr::Workflow::GlassBsdf and D91. Independent of the five
// reconstruction bits, which must never change transport.
#define TI_GLASS_BSDF 1024u
struct TiInterface {
    float from_ior,to_ior;
    uint op; // 0 thin, 1 enter, 2 exit, 3 inferred interior, 4 invalid
    uint slot;
#if HY_COMPACT_MEDIA
    float enclosing_ior;
#endif
};
TiInterface ti_boundary(TiMedia m,uint object_id,bool front,float ior,bool volume){
    TiInterface t;
    t.from_ior=ti_current_ior(m);
    t.to_ior=ior;
    t.op=0u;
    t.slot=0u;
#if HY_COMPACT_MEDIA
    t.enclosing_ior=t.from_ior;
#endif
#if !TI_SURFACE_ONLY && !TI_OPEN_ONLY
    if(volume){
        if(front){
            t.op=m.depth<8u?1u:4u;
        }else if(m.depth==0u){
            t.op=3u;
            t.from_ior=ior;
            t.to_ior=m.exterior;
        }else{
#if TI_SINGLE_SOLID
            t.op=2u;
            t.to_ior=m.depth>1u?t.from_ior:m.exterior;
#else
            // Pop the most recent matching entry, even for overlapping
            // shells in one mesh. Leaving a buried volume changes the
            // membership, but there is no optical boundary at that point.
#if HY_COMPACT_MEDIA
            [loop]for(uint j=0u;j<m.depth;j++)if(m.ids[j]==object_id){
                t.slot=j;
                t.op=2u;
                t.to_ior=j>0u?t.from_ior:(m.depth>1u?ti_compact_ior(m.ids[1]):m.exterior);
                t.enclosing_ior=t.to_ior;
                return t;
            }
#elif TI_HIT_QUEUE
            [loop]for(uint j=0u;j<m.depth;j++)if(m.ids[j]==object_id){
                t.slot=j;
                t.op=2u;
                t.to_ior=j>0u?t.from_ior:(m.depth>1u?ti_stack_ior(m,1u):m.exterior);
                return t;
            }
#else
            [loop]for(uint j=m.depth;j>0u;j--)if(m.ids[j-1u]==object_id){
                t.slot=j-1u;
                t.op=2u;
                t.to_ior=j<m.depth?t.from_ior:(j>1u?ti_stack_ior(m,max(j,2u)-2u):m.exterior);
                return t;
            }
#endif
            // A back face can lack an entry, e.g. liquid touching glass.
            // Infer its incident IOR as for an unpaired exit into air.
            // The ray leaves into the current medium without popping it.
            t.op=3u;
            t.to_ior=t.from_ior;
            t.from_ior=ior;
#endif
        }
    }
#endif
    return t;
}
#if !TI_HIT_QUEUE
#undef ti_stack_ior
#endif
// An oriented open interface refracts once. Its back face swaps the two
// indices. There is no closed region to push, pop or infer by ray parity.
TiInterface ti_surface_boundary(TiMedia m,uint object_id,bool front,float ior,bool volume,float flags){
#if !TI_SURFACE_ONLY
#if TI_OPEN_ONLY
    if(volume){
#else
    if(volume && (uint(flags)&16u)!=0u){
#endif
        TiInterface t;
        float outside=(uint(flags)&TI_GLASS_BSDF)!=0u?1:ti_current_ior(m);
        t.from_ior=front?outside:ior;
        t.to_ior=front?ior:outside;
        t.op=3u;
        t.slot=0u;
#if HY_COMPACT_MEDIA
        t.enclosing_ior=outside;
#endif
        return t;
    }
#endif
    TiInterface t=ti_boundary(m,object_id,front,ior,volume);
    // Stack membership still controls absorption. An authored relative
    // ratio only changes the interface law, not the geometry or winding.
    if(volume && (uint(flags)&TI_GLASS_BSDF)!=0u) {
        t.from_ior=front?1:ior;
        t.to_ior=front?ior:1;
    }
    return t;
}
bool ti_cross(inout TiMedia m,TiInterface t,uint object_id){
#if !TI_SURFACE_ONLY && !TI_OPEN_ONLY
    if(t.op==4u)return false;
    if(t.op==2u){
        m.depth--;
#if HY_COMPACT_MEDIA
        // Use the enclosing medium, even when the interface law specifies
        // an authored relative IOR independently of stack membership.
        m.current_ior=t.enclosing_ior;
        [unroll]for(uint i=0u;i<7u;i++){
            if(i>=t.slot && i<m.depth)m.ids[i]=m.ids[i+1u];
        }
#elif !TI_SINGLE_SOLID
        [loop]for(uint i=t.slot;i<m.depth;i++){
            m.ids[i]=m.ids[i+1u];
            m.indices[i]=m.indices[i+1u];
        }
#endif
    }
    if(t.op==1u){
#if HY_COMPACT_MEDIA
        ti_push_instance(m,object_id);
        m.current_ior=t.to_ior;
#elif TI_HIT_QUEUE
        ti_push_instance(m,object_id);
#else
        m.depth++;
        uint top=ti_media_top(m.depth);
        m.ids[top]=object_id;
        m.indices[top]=t.to_ior;
#endif
    }
#endif
    return true;
}
// Launch an embedded reflection on the incident segment. Keep the
// barycentric displacement and the retreat local until the final add.
float3 ti_incident_origin(float3 a,float3 e,float3 f,float2 uv,float3 retreat){
    precise float3 inside=a+((uv.x*e+uv.y*f)+retreat);
    return inside;
}
#if TI_PREFIX==4
float ti_solid_launch_error(float3 position,float3 normal){
    return dot(abs(normal),abs(position))*ti_launch_error;
}

// Only the launch point moves. Preserve the measured hit for shading,
// path length, light pdfs and motion. Account for the two FP32 roundings
// of the reconstructed point and the new origin at the scale of the hit.
float3 ti_scatter_origin(TiHit hit,bool through,bool solid,float3 view,bool arrived_inside){
#if TI_SURFACE_ONLY
    if(!solid)return hit.position;
#else
    bool embedded=arrived_inside && !through;
    if(!(solid || embedded))return hit.position;
#endif
    float3 a,e,f;
    ti_triangle_edges(hit.obj,hit.prim,a,e,f);
#if !TI_SURFACE_ONLY
    // Reflection on an embedded surface stays in the incident medium.
    // Its normal can point out of the enclosing shell where they meet.
    // Only the segment just traced is known to be on the incident side.
    // Primary membership is queried at the point itself. Moving it back
    // toward the camera could cross a shell already counted by ti_interior.
    if(!solid){
        float error=dot(abs(view),abs(hit.position))*2.38418579e-7f;
        return ti_incident_origin(a,e,f,hit.uv,view*min(error,hit.t));
    }
#endif
    float3 n=through?-hit.normal:hit.normal;
    float error=ti_solid_launch_error(hit.position,n);
    // A normal offset alone can cross the neighbouring wall of a fold.
    // Each barycentric coordinate times its altitude is the signed
    // distance to that edge. Resolve only overlaps with the error ball,
    // along the corresponding in-plane inward perpendiculars.
    float3 g=cross(e,f);
    float3 side=float3(length(e-f),length(f),length(e));
    float3 w=float3(1-hit.uv.x-hit.uv.y,hit.uv);
    float3 clearance=w*length(g)/side;
    float eps=length(hit.position)*ti_launch_error;
    float3 origin=hit.position;
    if(any(clearance<eps) && all(side>0) && dot(g,g)>=1.17549435e-38f && isfinite(dot(g,g))){
        float3 norm=normalize(g);
        float3 dist=max(0,eps-clearance)/side;
        origin+=cross(norm,dist.x*(f-e)-dist.y*f+dist.z*e);
    }
    precise float3 start=origin+n*error;
    return start;
}
float3 ti_depart(TiHit hit,bool through,bool solid){
    return ti_scatter_origin(hit,through,solid,0,false);
}
#if !TI_OPTICAL_INTERFACE_ONLY && !HY_COMPACT_MEDIA
// Trace backward from the first hit. Each unmatched exit adds one
// containing shell, including overlapping shells. Reverse the recovered
// list so the nearest entry takes priority. No per-instance CPU state.
bool ti_interior(inout TiMedia m,float3 position,float3 view,uint2 face){
    TiMedia pending=ti_media(m.exterior);
    RayDesc ray;
    ray.Origin=position;
    ray.Direction=view;
    ray.TMin=0;
    ray.TMax=3.402823466e38f;
    [loop]for(uint k=0;k<128u;k++){
        // Opaque panels cannot change medium membership. Filtering before
        // commit keeps even deep stacks of dry surfaces out of this budget.
        TI_RAY_QUERY(RAY_FLAG_FORCE_NON_OPAQUE) q;
#ifdef TI_INTERIOR_MASK
        q.TraceRayInline(scene_as,RAY_FLAG_NONE,TI_INTERIOR_MASK,ray);
#else
        q.TraceRayInline(scene_as,RAY_FLAG_NONE,255u,ray);
#endif
        while(q.Proceed()){
            if(q.CandidateType()!=CANDIDATE_NON_OPAQUE_TRIANGLE)continue;
            uint2 id=uint2(TI_CANDIDATE_OBJECT(q),TI_CANDIDATE_TRIANGLE(q));
            uint row=objects.Load(88+80*id.x);
            if(row>=TI_ROWS(0).y||read_image(0,int2(8,row)).w<=0)continue;
            if((uint(read_image(0,int2(1,row)).w)&16u)!=0u)continue;
            float2 uv=q.CandidateTriangleBarycentrics();
            if(ti_self(id,uv,face,view*q.CandidateTriangleRayT(),position,uint2(~0u,~0u),0,position))continue;
            if(ti_coverage(id.x,id.y,uv,true)>0)q.CommitNonOpaqueTriangleHit();
        }
        if(q.CommittedStatus()!=COMMITTED_TRIANGLE_HIT){
#if !TI_SINGLE_SOLID
            [loop]for(uint j=0;j<m.depth/2u;j++){
                uint b=m.depth-1u-j;
                uint id=m.ids[j];float eta=m.indices[j];
                m.ids[j]=m.ids[b];m.indices[j]=m.indices[b];
                m.ids[b]=id;m.indices[b]=eta;
            }
#endif
            return true;
        }
        // Advance on one ray, without accumulating origin rounding errors.
        ray.TMin=asfloat(asuint(max(0.0f,q.CommittedRayT()))+1u);
        uint obj=TI_COMMITTED_OBJECT(q);
        uint row=objects.Load(88+80*obj);
        float3 a,e,f;
        ti_triangle_edges(obj,TI_COMMITTED_TRIANGLE(q),a,e,f);
        float eta=max(1.0f,read_image(0,int2(3,row)).z);
        bool entering=dot(cross(e,f),view)<0;
        TiInterface t=ti_boundary(pending,obj,entering,eta,true);
        // An unmatched reverse exit encloses the camera. An unmatched
        // reverse entry (an open back plane) cannot establish membership.
        if(entering||t.op==2u){
            if(!ti_cross(pending,t,obj))return false;
        }else{
            TiInterface initial=ti_boundary(m,obj,true,eta,true);
            if(!ti_cross(m,initial,obj))return false;
        }
    }
    return false;
}
#endif
#endif
