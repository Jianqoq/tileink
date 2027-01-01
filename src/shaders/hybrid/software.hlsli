#if HY_SOFTWARE
// Each tree is depth first. A node consists of two float3 bounds, the row
// after its subtree and a leaf size. Only leaves carry a row of primitive
// indices. Neither traversal needs a stack or a depth/iteration cut-off.
bool hy_box(float3 o,float3 d,float minT,float maxT,uint4 lower,uint4 upper) {
    float3 a=asfloat(lower.xyz)-o,b=asfloat(upper.xyz)-o;
    [unroll]for(uint k=0;k<3;k++) {
        if (d[k]==0) {
            if(a[k]>0 || b[k]<0) return false;
        } else {
            float left=a[k]/d[k],right=b[k]/d[k];
            minT=max(minT,min(left,right));
            maxT=min(maxT,max(left,right));
        }
    }
    return minT<=maxT;
}
bool hy_owns_edge(float2 a,float2 b,float det) {
    float2 e=det<0?a-b:b-a;
    return e.y>0 || (e.y==0 && e.x<0);
}
// Shear onto the ray's dominant axis. Evaluate shared edge functions in
// the same order from both sides. A fractional shadow on a shared edge
// must attenuate once, never once per adjacent face.
bool hy_triangle(float3 o,float3 d,float3 a,float3 b,float3 c,bool halfOpen,out float t,out float2 uv) {
    t=0;uv=0;
    float3 ad=abs(d);
    uint z=ad.x>ad.y?0u:1u;
    if(ad.z>ad[z])z=2u;
    if(d[z]==0)return false;
    uint x=(z+1u)%3u,y=(x+1u)%3u;
    float2 slope=float2(d[x],d[y])/d[z];
    a-=o;b-=o;c-=o;
    precise float2 u=float2(a[x],a[y])-a[z]*slope;
    precise float2 v=float2(b[x],b[y])-b[z]*slope;
    precise float2 w=float2(c[x],c[y])-c[z]*slope;
    precise float3 bc=float3(v.x*w.y-v.y*w.x,w.x*u.y-w.y*u.x,u.x*v.y-u.y*v.x);
    if(any(bc<0)&&any(bc>0))return false;
    precise float det=bc.x+bc.y+bc.z;
    if(det==0 || !isfinite(det))return false;
    if(halfOpen && ((bc.x==0&&!hy_owns_edge(v,w,det)) ||
                    (bc.y==0&&!hy_owns_edge(w,u,det)) ||
                    (bc.z==0&&!hy_owns_edge(u,v,det))))return false;
    bc/=det;
    uv=bc.yz;
    t=dot(bc,float3(a[z],b[z],c[z]))/d[z];
    return isfinite(t);
}
uint hy_instance(uint id){return 16u+112u*id;}
float3 hy_transform(float3 point0,uint at,float w) {
    float4 a=float4(point0,w);
    return float3(dot(asfloat(soft_top.Load4(at)),a),dot(asfloat(soft_top.Load4(at+16u)),a),
                 dot(asfloat(soft_top.Load4(at+32u)),a));
}
float3 hy_prior(TiHit h,out bool valid) {
    uint at=hy_instance(h.obj);
    valid=soft_top.Load(at+100u)!=0;
    return hy_transform(hy_transform(h.position,at,1),at+48u,1);
}
struct HyTrace {
    TiHit hit;
    float tr;
    float blocker;
    bool found;
};
// A visibility query keeps cumulative coverage independent of the closest
// blocker. A camera/reflection query instead contracts the working interval.
#if HY_REAR_TRANSMISSION
HyTrace hy_walk_sheet(float3 o,float3 d,float lo,float hi,uint mask,uint2 source,uint2 target,
                      uint enclosing,float3 departure,bool shadow,bool scattering,bool nearest,
                      inout TiShadowSheet sheet) {
#else
HyTrace hy_walk(float3 o,float3 d,float lo,float hi,uint mask,uint2 source,uint2 target,
                uint enclosing,float3 departure,bool shadow,bool scattering,bool nearest) {
#endif
    HyTrace q=(HyTrace)0;
    q.tr=1;
    q.blocker=3.402823466e38f;
    if(mask==0u || !any(d!=0) || !(hi>=lo))return q;
    uint top=soft_top.Load(0);
    uint endTop=soft_top.Load(top),ti=1u;
    [loop]while(ti<endTop) {
        uint at=top+16u*ti;
        uint4 lower=soft_top.Load4(at),upper=soft_top.Load4(at+16u);
        bool overlap=hy_box(o,d,lo,hi,lower,upper);
        ti=(overlap && upper.w==0)?ti+2u:lower.w;
        if(!overlap || upper.w==0)continue;
        uint4 group=soft_top.Load4(at+32u);
        [loop]for(uint k=0;k<upper.w;k++) {
            uint obj=group[k];
            uint inst=hy_instance(obj);
            if((mask&soft_top.Load(inst+96u))==0)continue;
            float4 info=ti_table(objects,1u+obj*5u);
            uint slot=uint(info.x);
            uint4 mesh=soft_data.Load4(16u*slot);
            // Keep the direction unnormalized so world ray t survives
            // nonuniform and negative scales.
            float3 local=hy_transform(o,inst,1),ray=hy_transform(d,inst,0);
            uint end=soft_data.Load(mesh.w),j=1u;
            [loop]while(j<end) {
                uint node=mesh.w+16u*j;
                uint4 a=soft_data.Load4(node),b=soft_data.Load4(node+16u);
                bool inside=hy_box(local,ray,lo,hi,a,b);
                j=(inside && b.w==0)?j+2u:a.w;
                if(!inside || b.w==0)continue;
                uint4 faces=soft_data.Load4(node+32u);
                [loop]for(uint i=0;i<b.w;i++) {
                    uint2 id=uint2(obj,faces[i]);
                    if(all(id==source)||all(id==target))continue;
                    uint3 v=mesh.x+uint(info.w)*soft_data.Load3(mesh.y+id.y*12u);
                    float t;float2 uv;
                    if(!hy_triangle(local,ray,asfloat(soft_data.Load3(v.x)),asfloat(soft_data.Load3(v.y)),
                        asfloat(soft_data.Load3(v.z)),shadow,t,uv)||t<lo||t>hi)continue;
                    if(shadow && !scattering && (t<=lo||t>=hi))continue;
                    if(ti_self(id,uv,source,d*t,o,target,(hi-t)*d,o+hi*d,departure))continue;
                    if(enclosing==obj && obj!=source.x && ti_inward_contact(id,o,d,t))continue;
                    float alpha=saturate(ti_coverage(obj,id.y,uv,!shadow||scattering));
                    if(alpha<=0)continue;
                    if(shadow){
#if HY_REAR_TRANSMISSION
                        if(sheet.enabled){
                            sheet.tint*=ti_shadow_sheet_filter(id,uv,o+t*d,d,t);
                            if(!any(sheet.tint>0) && !nearest){q.tr=0;return q;}
                            continue;
                        }
#endif
                        if(alpha==1 && q.tr>0) q.blocker=t;
                        else if(q.tr>0 || alpha==1) q.blocker=min(q.blocker,t);
                        q.tr*=1-alpha;
                        if(q.tr==0 && !nearest)return q;
                    }else{
                        q.found=true;
                        q.hit.obj=obj;q.hit.prim=id.y;q.hit.t=t;q.hit.uv=uv;
                        q.hit.position=o+d*t;
                        hi=t;
                    }
                }
            }
        }
    }
    return q;
}
#if HY_REAR_TRANSMISSION
HyTrace hy_walk(float3 o,float3 d,float lo,float hi,uint mask,uint2 source,uint2 target,
                uint enclosing,float3 departure,bool shadow,bool scattering,bool nearest) {
    TiShadowSheet sheet=ti_shadow_sheet(false);
    return hy_walk_sheet(o,d,lo,hi,mask,source,target,enclosing,departure,shadow,scattering,nearest,sheet);
}
float ti_trace_transmittance(float3 a,float3 v,float lo,float hi,uint2 from_id,uint2 to_id,uint mask,
                             float3 departure,bool scattering,bool direct_light,inout TiShadowSheet sheet){
    if(!(dot(v,v)>0))return 0;
#ifdef TI_DIRECT_MASK
    mask=mask==0u?0u:(direct_light?TI_DIRECT_MASK:TI_SECONDARY_MASK);
#endif
    return hy_walk_sheet(a,v,lo,hi,mask,from_id,to_id,~0u,departure,true,scattering,false,sheet).tr;
}
#endif
bool ti_trace_from(float3 o,float3 d,float lo,float hi,uint mask,uint2 source,uint enclosing,
                   out TiHit h,float3 departure=0,bool any_blocker=false,bool lens=false,uint2 target=~0u) {
#ifdef TI_DIRECT_MASK
    mask=mask==0u?0u:(lens?TI_CAMERA_MASK:TI_SECONDARY_MASK);
#endif
    HyTrace result=hy_walk(o,d,lo,hi,mask,source,target,enclosing,departure,false,false,false);
    h=result.hit;
    return result.found;
}
bool ti_closest_from(float3 o,float3 d,float lo,float hi,uint mask,uint2 source,out TiHit h,bool lens=false){
    if(!ti_trace_from(o,d,lo,hi,mask,source,~0u,h,0,false,lens))return false;
    // D109. Even the camera hit launches visibility rays. Reconstruct it
    // on its triangle so a shared edge cannot shadow the neighboring face.
    ti_resolve_geometry(h,d,true);
    return true;
}
bool ti_closest(float3 o,float3 d,float lo,float hi,uint mask,out TiHit h) {
    return ti_closest_from(o,d,lo,hi,mask,~0u,h,true);
}
float ti_transmittance(float3 a,float3 v,float lo,float hi,uint2 from_id,uint2 to_id,uint mask,
                       float3 departure=0,bool scattering=false,bool direct_light=false){
    if(!(dot(v,v)>0))return 0;
#ifdef TI_DIRECT_MASK
    mask=mask==0u?0u:(direct_light?TI_DIRECT_MASK:TI_SECONDARY_MASK);
#endif
    return hy_walk(a,v,lo,hi,mask,from_id,to_id,~0u,departure,true,scattering,false).tr;
}
#endif
