// H36. Trace the same planar Snell path for the virtual receiver and its
// footprint. Previous-frame motion follows that receiver through the old
// interfaces. The replay only intersects planes and never traces the scene.
static const uint PSR_PLANES=6u;
struct PsrPlaneH {
    float3 x,n,previous_x,previous_n;
    float eta; // zero is a specular reflection
};
struct PsrPathH {
    PsrPlaneH planes[PSR_PLANES];
    uint length;
    bool active,previous,mirror;
#if !PRISM
    bool rough_transmission;
    float spread,radius;
#endif
};

#if PRISM
struct SpectralReceiverH {
    float3 position, normal;
    uint object;
};
bool spectral_guide_agrees_h(SpectralReceiverH a,float4 guide_a,
                             SpectralReceiverH b,float4 guide_b){
    float footprint=pixel_width(depth_at(a.position));
    return guide_a.z>0&&guide_b.z>0&&a.object==b.object&&
        (guide_a.w<0)==(guide_b.w<0)&&dot(a.normal,b.normal)>0.999&&
        abs(dot(a.normal,b.position-a.position))<=footprint&&
        all(abs((guide_a.xy-guide_b.xy)*float2(SIZE))<=1.);
}
#endif

#if !HY_SOFTWARE
float3 psr_old_triangle_point_h(TiHit h,out bool valid){
    uint object;
    float3 local=ti_object_local(h,TI_RAW(55u).y,object);
    valid=object!=~0u;
    if(!valid)return h.position;
    return mul(ti_old_model(object),float4(local,1));
}
bool psr_rigid_h(TiHit h){
    return TI_RAW(55u).x==1u ||
        (TI_RAW(55u).x==3u&&asfloat(objects.Load(16+80*h.obj+12))>=0);
}
#endif
float3 psr_old_point_h(TiHit h,out bool valid){
#if HY_SOFTWARE
    return hy_prior(h,valid);
#else
    if(psr_rigid_h(h)){
        valid=true;
        return h.position;
    }
    return psr_old_triangle_point_h(h,valid);
#endif
}

void psr_push_h(inout PsrPathH path,Patch s,TiHit h,float eta){
    if(path.length==PSR_PLANES){
        path.active=false;
        return;
    }
    PsrPlaneH plane=(PsrPlaneH)0;
    plane.x=s.x;
    plane.n=s.m.n;
    plane.eta=eta;
    if(path.previous){
        bool valid;
        plane.previous_x=psr_old_point_h(h,valid);
        path.previous=path.previous&&valid;
#if !HY_SOFTWARE
        plane.previous_n=plane.n;
        if(valid&&!psr_rigid_h(h)){
            float3 x,y,z;
            ti_triangle(h.obj,h.prim,x,y,z);
            float sign0=dot(plane.n,cross(y-x,z-x))>=0?1:-1;
            h.uv=0;
            float3 a=psr_old_triangle_point_h(h,valid);
            h.uv=float2(1,0);
            float3 b=psr_old_triangle_point_h(h,valid);
            h.uv=float2(0,1);
            float3 c=psr_old_triangle_point_h(h,valid);
            float3 old_normal=sign0*cross(b-a,c-a);
            path.previous=valid&&dot(old_normal,old_normal)>1.e-25;
            plane.previous_n=unit_h(old_normal,plane.n);
        }
#else
        float3 tangent=side_h(plane.n), bitangent=cross(plane.n,tangent);
        h.position=plane.x+tangent;
        float3 b=hy_prior(h,valid);
        h.position=plane.x+bitangent;
        float3 c=hy_prior(h,valid);
        float3 old_normal=cross(b-plane.previous_x,c-plane.previous_x);
        path.previous=valid&&dot(old_normal,old_normal)>1.e-25;
        plane.previous_n=unit_h(old_normal,plane.n);
#endif
    }
    path.planes[path.length++]=plane;
#if !PRISM
    if(path.rough_transmission){
        // H53. First-order angular footprint of a planar Snell interface.
        // Lateral transport accumulates only across real ray segments.
        float nv=saturate(dot(s.v,s.m.n));
        float ct=sqrt(saturate(1-eta*eta*(1-nv*nv)));
        if(ct<=0){
            path.active=false;
            return;
        }
        // Bound the tangential and sagittal magnifications separately.
        float tangent=eta*nv/ct;
        float microfacet=s.m.rough>0?max(.001,s.m.rough*s.m.rough):0;
        path.spread=max(eta,tangent)*path.spread+
            microfacet*max(abs(1-eta),abs(1-tangent));
    }
#endif
}

bool psr_walk_h(PsrPathH path,bool previous,float2 pixel,
                float3 receiver_x,float3 receiver_n,out float3 actual,out float3 apparent){
    actual=0;
    apparent=0;
    float3 org,dir;
    float unused;
    optical_ray_h(pixel,previous?51u:7u,org,dir,unused);
    float3 origin=org, camera_dir=dir;
    float distance=0,scale=1;
    [loop]for(uint i=0u;i<path.length;i++){
        PsrPlaneH plane=path.planes[i];
        float3 x=previous?plane.previous_x:plane.x;
        float3 n=previous?plane.previous_n:plane.n;
        float denominator=dot(n,dir);
        if(denominator>=-1.e-5)return false;
        float t=dot(n,x-org)/denominator;
        if(t < -1.e-5)return false;
        distance+=max(t,0)*scale;
        org+=t*dir;
        if(plane.eta==0){
            dir=reflect(dir,n);
        }else{
            dir=refract(dir,n,plane.eta);
            if(dot(dir,dir)<.5)return false;
            scale*=plane.eta;
        }
    }
    float denominator=dot(receiver_n,dir);
    if(abs(denominator)<=1.e-5)return false;
    float t=dot(receiver_n,receiver_x-org)/denominator;
    if(t<0)return false;
    actual=org+t*dir;
    apparent=origin+(distance+t*scale)*camera_dir;
    return all(isfinite(actual))&&all(isfinite(apparent));
}

float2 psr_motion_h(PsrPathH path,TiHit h,Patch hit,float3 virtual_x,float2 pixel){
    if(settings.options.z==0u)return 0;
    // A missing correspondence may use the current spatial guide, but
    // it must not reproject to the glass or an unrelated receiver.
    const float2 invalid_motion=float2(2,2);
    if(!path.previous)return invalid_motion;
    bool valid;
    float3 old=psr_old_point_h(h,valid);
    if(!valid)return invalid_motion;
    float4 clip=project_h(float4(virtual_x+(old-hit.x),1),16u);
    if(clip.w<=0)return invalid_motion;
    float2 guess=raster_h(clip);
    // A fixed receiver plane through the old barycentric point is just
    // a 2D chart for solving the ray endpoint. Motion does not assume
    // that the receiver's old shading normal matches this chart.
    float3 u=side_h(hit.ng),v=cross(hit.ng,u);
    [loop]for(uint i=0u;i<4u;i++){
        if(any(!isfinite(guess))||any(guess<0)||any(guess>=float2(SIZE)))break;
        float3 center,right,down,unused;
        if(!psr_walk_h(path,true,guess,old,hit.ng,center,unused)||
           !psr_walk_h(path,true,guess+float2(1,0),old,hit.ng,right,unused)||
           !psr_walk_h(path,true,guess+float2(0,1),old,hit.ng,down,unused))break;
        float2 a=float2(dot(right-center,u),dot(right-center,v));
        float2 b=float2(dot(down-center,u),dot(down-center,v));
        float2 error=float2(dot(old-center,u),dot(old-center,v));
        float det=a.x*b.y-a.y*b.x;
        if(abs(det)<=1.e-5*sqrt(dot(a,a)*dot(b,b)))break;
        float2 move=float2(error.x*b.y-error.y*b.x,a.x*error.y-a.y*error.x)/det;
        if(all(abs(move)<.0625)){
            float2 resolved=guess+move;
            if(all(resolved>=0)&&all(resolved<float2(SIZE)))
                return (resolved-pixel+AA_OFFSETS.xy-AA_OFFSETS.zw)/float2(SIZE);
            break;
        }
        guess+=move;
    }
    return invalid_motion;
}

float4 psr_guide_h(PsrPathH path,uint2 p,TiHit h,Patch hit){
    float2 pixel=float2(p)+.5;
    float3 x,right,down,unused;
    if(!psr_walk_h(path,false,pixel,hit.x,hit.m.n,unused,x)||
       !psr_walk_h(path,false,pixel+float2(1,0),hit.x,hit.m.n,unused,right)||
       !psr_walk_h(path,false,pixel+float2(0,1),hit.x,hit.m.n,unused,down))return 0;
    float3 n=cross(right-x,down-x);
    float len2=dot(n,n);
    if(len2<=1.e-25)return 0;
    n*=rsqrt(len2);
    if(dot(n,toward_eye(x))<0)n=-n;
    // Store both oct coordinates in the 24 exact integer bits of float32.
    float2 oct=n.xy/dot(1,abs(n));
    if(n.z<0)oct=(1-abs(oct.yx))*lerp(-1,1,step(0,oct));
    uint2 packed=uint2(round(saturate(oct*.5+.5)*4095));
    return float4(psr_motion_h(path,h,hit,x,pixel),depth_at(x),float(packed.x|(packed.y<<12u)));
}

// Panteleev (2020), Primary Surface Replacement. An exact planar mirror
// maps the receiver back into camera space by reversing the reflection chain.
float4 mirror_psr_guide_h(PsrPathH path,uint2 p,TiHit h,Patch hit,out bool stationary_receiver){
    float3 x=hit.x,n=hit.m.n;
    bool valid=false;
    float3 prior=path.previous?psr_old_point_h(h,valid):hit.x;
    float receiver_shift=length(prior-hit.x);
    for(uint remaining=path.length;remaining>0;--remaining){
        PsrPlaneH plane=path.planes[remaining-1];
        x-=2*plane.n*dot(x-plane.x,plane.n);
        n=reflect(n,plane.n);
        if(valid)prior-=2*plane.previous_n*dot(prior-plane.previous_x,plane.previous_n);
    }
    if(dot(n,toward_eye(x))<0)n=-n;
    float2 oct=n.xy/dot(1,abs(n));
    if(n.z<0)oct=(1-abs(oct.yx))*lerp(-1,1,step(0,oct));
    uint2 packed=uint2(round(saturate(oct*.5+.5)*4095));
    float4 old_clip=project_h(float4(prior,1),16u);
    float2 old_pixel=raster_h(old_clip);
    float2 motion=0;
    if(settings.options.z!=0u){
        motion=2;
        if(valid&&old_clip.w>0&&all(old_pixel>=0)&&all(old_pixel<float2(SIZE)))
            motion=(old_pixel-(float2(p)+.5)+AA_OFFSETS.xy-AA_OFFSETS.zw)/float2(SIZE);
    }
    float depth=depth_at(x);
    stationary_receiver=valid&&receiver_shift<.25*pixel_width(depth);
    return float4(motion,depth,float(packed.x|(packed.y<<12u)));
}
