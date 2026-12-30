
// Project a line, then advance along its major screen axis. Recover the
// ray parameter from the homogeneous coordinate at each step [H2,H8,H15].
// Reject discontinuities rather than bending the ray to a nearby surface.
#if STAGE_trace_optical && !SKIP_SCREEN && !CONTINUE_GLASS
bool screen_cast(Patch a,float3 dir,out TiHit h){
    h=(TiHit)0;
    float4 o=project_h(float4(a.x,1),12);
    float4 w=project_h(float4(dir,0),12);
    if(o.w<=0)return false;
    float2 base_uv=raster_h(o);
    float2 delta=(w.xy-o.xy*w.w/o.w)*float2(.5,-.5)*float2(SIZE);
    float major=max(abs(delta.x),abs(delta.y));
    if(major<1.e-5)return false;
    float2 unit=delta/major;
    [loop]for(uint step=1;step<=LIMITS.x;++step){
        float denom=major-w.w*step;
        if(denom<=0)break;
        float t=step*o.w/denom;
        float2 uv=base_uv+step*unit;
        int2 q=int2(floor(uv));
        if(!inside_view(q))break;
        float span=abs(w.w)*t/max(1.,float(step));
        if(abs(depth_at(a.x+t*dir)-tag_h(q).w)>OPTICS.x+span)continue;
        float4 pos=position_h(q);
        if(pos.w==0)continue;
        float3 n=geom_h(q);
        float face=dot(n,dir);
        if(abs(face)<=1.e-5)continue;
        float t_plane=dot(n,pos.xyz-a.x)/face;
        if(t_plane<=0)continue;
        float3 x=a.x+t_plane*dir;
        float4 hit_clip=project_h(float4(x,1),12);
        if(hit_clip.w<=0||any(abs(raster_h(hit_clip)-(float2(q)+.5))>1.))continue;
        TiHit candidate=primary_hit(q);
        if(all(a.primitive==uint2(candidate.obj,candidate.prim)))continue;
        // Compute the intersection on the candidate triangle. Never
        // reuse its pixel center, which has the wrong UV on thin strips.
        float3 anchor,e,f;
        ti_triangle_edges(candidate.obj,candidate.prim,anchor,e,f);
        float3 k=cross(dir,f);
        float det=dot(e,k);
        if(det==0)continue;
        float3 local=a.x-anchor;
        float3 l=cross(local,e);
        float2 bary=float2(dot(local,k),dot(dir,l))/det;
        if(any(bary<0)||dot(bary,1)>1)continue;
        float distance=dot(f,l)/det;
        if(distance<=0)continue;
        candidate.uv=bary;
        candidate.t=distance;
        ti_resolve_geometry(candidate,dir,true);
        h=candidate;
        return true;
    }
    return false;
}
#endif
