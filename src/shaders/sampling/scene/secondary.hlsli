#if TI_OPTICAL
// Optical flow is measured in the previous jittered film. A planar mirror
// has an exact virtual target. For curved glass use a locally parallel
// interface and the refracted virtual depth (a first-order approximation).
bool ti_needs_pose(TiHit hit){
    uint motion=TI_RAW(12).y;
    // Negative vertex stride marks a posed mesh. A placement-only
    // change still needs the old affine matrix for every mesh.
    return motion==1u || (motion==2u && ti_table(objects,1u+5u*hit.obj).w<0);
}
float3 ti_prior_point(TiHit hit,bool moved){
    if(!moved)return hit.position;
    uint motion_object;
    float3 x=ti_object_local(hit,TI_RAW(12).z,motion_object);
#if TI_ORDERED_MATH
    return ti_rg_position(ti_old_model(motion_object),x);
#else
    return mul(ti_old_model(motion_object),float4(x,1));
#endif
}
float2 ti_virtual_motion(uint2 p,TiHit primary,TiHit target,float3 view,float3 n,
                         float travel,bool through){
    if(TI_RAW(12).x==0)return 1e8f;
    bool moved=ti_needs_pose(primary);
    float3 plane=ti_prior_point(primary,moved);
    float3 prior_hit=ti_prior_point(target,ti_needs_pose(target));
    float3 anchor;
    if(through){
        float3 relative=(prior_hit-plane)-(target.position-primary.position);
        anchor=plane-view*travel+relative;
    }else{
        // Transport the smooth normal by the change of facet orientation,
        // including skinned triangles. Reject collapsed and flipped facets.
        if(moved){
            float3 a,e,f;
            ti_triangle_edges(primary.obj,primary.prim,a,e,f);
            primary.uv=0;
            float3 b=ti_prior_point(primary,true);
            primary.uv=float2(1,0);
            float3 u=ti_prior_point(primary,true)-b;
            primary.uv=float2(0,1);
            float3 v=ti_prior_point(primary,true)-b;
            float3 current=normalize(cross(e,f)),old_n=normalize(cross(u,v));
            float cos_angle=dot(current,old_n);
            if(!(cos_angle>0))return 1e8f;
            float3 axis=cross(current,old_n);
            n+=cross(axis,n)+cross(axis,cross(axis,n))/(1+cos_angle);
        }
        anchor=prior_hit-2*n*dot(n,prior_hit-plane);
    }
    float4x4 vp=float4x4(asfloat(TI_RAW(13)),asfloat(TI_RAW(14)),asfloat(TI_RAW(15)),asfloat(TI_RAW(16)));
#if TI_ORDERED_MATH
    float4 clip=ti_rg_project(vp,anchor);
#else
    float4 clip=mul(vp,float4(anchor,1));
#endif
    if(!(clip.w>0 && clip.z>=0 && clip.z<=clip.w))return 1e8f;
    float2 uv=(clip.xy/clip.w*float2(0.5f,-0.5f)+0.5f)*settings.region.xy;
    if(any(uv<0)||any(uv>=settings.region.xy))return 1e8f;
    return uv-(float2(p)+0.5f);
}
// Check the coordinate actually consumed by reconstruction. Interpolating
// two individually valid vectors can still land on a third object.
bool ti_same_path(uint2 p,float2 flow,uint primary,uint target,bool through){
    float2 uv=float2(p)+0.5f+flow;
    if(TI_RAW(12).x==0u || !all(uv>=0) || !all(uv<float2(settings.region.xy)))return false;
    // The ID plane is always last, whether the preceding frame also
    // needed a public pair of optical vectors or wrote them to RR.
    uint width,height;
    prior_secondary.GetDimensions(width,height);
    float4 old=TI_LOAD(prior_secondary,uint2(uv)+uint2(0,height-settings.region.y));
    return old.x==float(primary+1u) && (through?old.z:old.y)==float(target+1u);

}
float2 ti_track_lobe(uint2 p,TiHit hit,TiLobes l,float3 view,bool through,
                     TiMedia media,TiInterface boundary,out float distance,out float identity,
                     out float3 target_normal,out float apparent,out bool thin_exit,
                     float2 receiver=0){
    distance=65504;
    identity=0;
    target_normal=0;
    apparent=0;
    thin_exit=false;
    float eta=l.thin!=0u?1:l.eta;
#if TI_ORDERED_MATH
    // The optical reflection guide rounds both x and z products before
    // accumulating y. A different order can reject a valid previous hit.
    precise float xz=view.x*l.n.x+view.z*l.n.z;
    float3 d=through?refract(-view,l.n,eta):mad(2.0f*mad(view.y,l.n.y,xz),l.n,-view);
#else
    float3 d=through?refract(-view,l.n,eta):reflect(-view,l.n);
#endif
    if((through?-1:1)*dot(d,hit.normal)<=0)return 1e8f;
    TiHit start=hit,guide;
    float optical=0,travel=0,ratio=1;
    bool solid=l.thin==0u;
    if(through){
        if(!ti_cross(media,boundary,hit.obj))return 1e8f;
        ratio=eta;
    }
    // A local parallel-layer approximation. Each segment contributes
    // its own apparent depth. Air behind a slab must not be scaled by
    // the entry IOR. Bound work and reject incomplete chains and TIR.
    [loop]for(uint step=0;step<9;step++){
        if(!ti_closest_from(ti_depart(start,through,solid),d,0,65504-travel,255u,
                            uint2(start.obj,start.prim),guide))break;
        travel+=guide.t;
        optical+=ratio*guide.t;
        if(through){
            uint row=objects.Load(88+80*guide.obj);
            if(row>=TI_ROWS(0).y)break;
            float4 tr=read_image(0,int2(8,row)),mr=read_image(0,int2(1,row));
            if(tr.z>0.5f && mr.x<0.5f && mr.y<0.3f){
#if TI_SURFACE_ONLY
                // A transmitting sheet never enters the medium stack.
                solid=false;
#else
                solid=tr.w>0;
#endif
                if(solid){
                    float3 a,e,f;
                    ti_triangle_edges(guide.obj,guide.prim,a,e,f);
                    TiInterface layer=ti_surface_boundary(media,guide.obj,dot(cross(e,f),d)<0,
                        max(1.0f,read_image(0,int2(3,row)).z),true,mr.w);
                    if(!ti_cross(media,layer,guide.obj))break;
                    // The reflected path does not depend on finding a
                    // receiver behind the pane or on the exit direction.
                    if(step==0u && media.depth==0u)
                        thin_exit=abs(travel-optical)<=ti_camera_cone(hit.position).x;
                    float rel=layer.from_ior/layer.to_ior;
                    d=refract(d,guide.normal,rel);
                    if(dot(d,guide.normal)>=0)break;
                    ratio*=rel;
                }
                start=guide;
                continue;
            }
        }
        identity=float(guide.obj+1u);
        distance=travel;
        target_normal=guide.normal;
        // Only substitute a virtual plane after leaving the stack. If
        // refraction displaced depth by more than a pixel footprint or
        // bent the exit ray, a lens needs the original receiver guides.
        // This decision must also be valid on cuts and disocclusions.
        float bend=1-saturate(dot(-view,d));
        if(through && step>0u && media.depth==0u && bend<=0.0005f
           && abs(travel-optical)<=ti_camera_cone(hit.position).x)
            apparent=optical;
        float2 flow=ti_virtual_motion(p,hit,guide,view,l.n,optical,through);
        if(!ti_same_path(p,flow,hit.obj,guide.obj,through))return 1e8f;
#if !TI_FILTER_OUTPUT || TI_DISTANT_PATH
        if(through && step>0u){
            // Exit direction is invariant for parallel panes. A strongly
            // curved lens violates the virtual plane model. Fall back to
            // receiver motion instead of smearing across unrelated pixels.
#if TI_FILTER_OUTPUT
            float2 surface=receiver;
#else
            float2 surface=TI_LOAD(primary_hits,p+uint2(0,2*settings.region.y)).xy;
#endif
            float mix_amount=smoothstep(0.0005f,0.02f,bend);
            if(mix_amount>0){
                if(!all(abs(surface)<65504))return 1e8f;
                flow=lerp(flow,surface,mix_amount);
                if(!ti_same_path(p,flow,hit.obj,guide.obj,through))return 1e8f;
            }
        }
#endif
        return flow;
    }
    return 1e8f;
}
void ti_secondary(uint2 p,TiHit hit,TiLobes l,float3 view,bool glass,TiMedia media,TiInterface boundary,inout TiSignals g){
    float a,b=65504,reflected,transmitted=0;
    float3 mirror_n,behind_n;
    float mirror_depth,behind_depth=0;
    bool unused,thin_exit=false;
    float2 r=ti_track_lobe(p,hit,l,view,false,media,boundary,a,reflected,mirror_n,mirror_depth,unused);
    float2 t=1e8f;
    float2 receiver=0;
#if TI_FILTER_OUTPUT && TI_DISTANT_PATH
    receiver=g.screen.xy;
#endif
    if(glass)t=ti_track_lobe(p,hit,l,view,true,media,boundary,b,transmitted,behind_n,behind_depth,thin_exit,receiver);
    float fresnel=glass?ti_interface_f(l,saturate(dot(view,l.n))):1;
    bool refracted=glass && b<65504 && fresnel<0.5f;
#if TI_RR_OUTPUT
    g.motion=r;
#else
    g.motion=refracted?t:r;
#endif
    g.specular_distance=refracted?b:a;
    float4 target=float4(float(hit.obj+1u),reflected,transmitted,g.specular_distance);
#if TI_RR_GLASS
    // A grazing pane can be dominated by reflection. Its reflected
    // creases are independent of the choice of receiver motion.
    bool mirror=thin_exit && reflected>0 && 3*fresnel>=1;
    if((mirror || behind_depth>0) && boundary.op==1u && reflected>0 && fresnel>0){
        g.normal=reflect(mirror_n,l.n);
        g.specular_distance=a;
        target.w=a;
    }
    // Include both interfaces of a near-parallel pane when choosing the
    // motion and depth pair. The internal reflection series sums to
    // 2F/(1+F) for parallel lossless glass.
    if(boundary.op==1u && (mirror || behind_depth>0)){
        float depth=mirror?a:behind_depth;
        float2 flow=mirror?r:t;
        float z=min(65504.f,abs(dot(asfloat(TI_RAW(25)),float4(hit.position-view*depth,1))));
#if TI_RR_OUTPUT
        g.screen=float3(flow,z);
#else
        t=flow;
        // The full RR atlas already stores specular distance. Its private
        // optics.w can carry negative virtual view depth without a new UAV.
        target.w=-z;
#endif
    }
#endif
#if TI_RR_OUTPUT
    g.optical_target=target;
#else
    secondary_out[p]=float4(r,t);
    secondary_out[p+uint2(0,settings.region.y)]=target;
#endif
}
#endif
