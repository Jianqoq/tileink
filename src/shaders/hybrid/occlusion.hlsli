// The horizon integral is evaluated analytically in each camera slice.
// Integrate (a*cos(t) + b*sin(t))*sin(t) over the visible normal hemisphere.
float hy_arc(float a,float b,float h){
    float s2=saturate(1-h*h);
    return max(0,0.5f*(a*s2+b*(acos(h)-h*sqrt(s2))));
}
float hy_gtao(uint2 p,float3 pos,HySurface m,float radius){
    float width=hy_pixel_width(m.depth);
    float pixels=radius/max(1e-6f,width);
    if(pixels<1 || !any(hy_diffuse(m)>0))return 1;
    float3 view=normalize(HY_CAMERA-pos);
    float a=saturate(dot(m.n,view));
    // Match the reconstruction footprint. The mapping has determinant -4
    // and is invertible for every odd span. When filtering is disabled,
    // retain the default sampling pattern for comparison.
    uint span=HY_AO_HALF==0 ? 5u : 2u*uint(HY_AO_HALF)+1u;
    uint2 strata=(2u*p.x+uint2(1u,span-1u)*p.y)%span;
    float2 phase=(float2(span*strata+strata.yx)+0.5f)/float(span*span);
    // Oblique receivers compress the horizon across a pixel footprint.
    // Keep all three slices there and wherever the spatial filter is narrow.
    uint slices=HY_AO_HALF>=2 && a>=0.5f ? 1u : 3u;
    // A wide spatial footprint and diffuse reconstruction jointly cover
    // the intervening strata. Unfiltered and standalone AO retain all taps.
    uint steps=HY_AO_HALF>=2 && TI_RAW(23u).w==2u && m.depth<HY_NRD_RANGE &&
        TI_RAW(0u).z==0u ? 4u : 8u;
    // Filtered Beauty already integrates interleaved azimuths in the
    // spatial kernel. The unoccluded integral averaged over azimuth is
    // one. Accumulate the blocked part before clamping the filtered AO.
    bool interleaved=steps==4u && TI_RAW(0u).w!=0u;
    if(interleaved)slices=1u;
    float open=0,visible=0;
    float3 dx=float3(asfloat(TI_RAW(7u).x),asfloat(TI_RAW(8u).x),asfloat(TI_RAW(9u).x))/HY_SIZE.x;
    float3 dy=-float3(asfloat(TI_RAW(7u).y),asfloat(TI_RAW(8u).y),asfloat(TI_RAW(9u).y))/HY_SIZE.y;
    [loop]for(uint i=0;i<slices;i++){
        float s,c;sincos((i+phase.x)*(HY_PI/slices),s,c);
        float3 v=c*dx+s*dy;
        float3 tangent=hy_unit(v-view*dot(view,v),hy_axis(view));
        float bt=dot(m.n,tangent);
        float bound=-bt*rsqrt(max(1.e-10f,a*a+bt*bt));
        open+=a+bt*asin(clamp(-bound,-1,1));
        [unroll]for(int side=-1;side<=1;side+=2){
            float b=side*bt;
            float start=side*bound;
            float horizon=start;
            float offset=frac(phase.y+0.618033989f*i+(side>0?0.5f:0));
            [loop]for(uint j=0;j<steps;j++){
                float t=(j+offset)/steps;
                // Blend linear and quadratic spacing. Pure quadratic
                // leaves long gaps in the outer part of a grazing slice.
                float distance=lerp(1.0f,pixels,0.5f*t*(1+t));
                float2 q=round(float2(p)+side*float2(c,s)*distance);
                bool valid=all(q>=0) && all(q<HY_SIZE);
                float4 hit=TI_LOAD(receivers,hy_plane(uint2(clamp(q,0,float2(HY_SIZE-1u))),3u));
                float3 delta=hit.xyz-pos;
                float d2=dot(delta,delta);
                // Rounding the tap to a texel center changes its azimuth.
                // A coplanar point never raises the geometric horizon.
                valid=valid && hit.w!=0 && d2>0 && d2<radius*radius && dot(delta,m.g)>width*0.001f;
                float cosine=clamp(dot(delta,view)*rsqrt(d2),-1,1);
                float fade=saturate(2*(1-d2/(radius*radius)));
                horizon=max(horizon,valid?lerp(start,cosine,fade):start);
            }
            visible+=hy_arc(a,b,clamp(horizon,-1,1));
        }
    }
    if(interleaved)return 1-(open-visible);
    return open>1.e-5f?saturate(visible/open):1;
}
// A local contact cannot replace missing world geometry. Stop on leaving
// the view; depth breaks further away than the thickness prove no contact.
float hy_contact(uint2 p,float3 pos,HySurface m,float len,float thickness) {
    if(len<=0 || !any(HY_RADIANCE>0) || dot(m.g,HY_SUN.xyz)<=0)return 1;
    float bias=max(1.e-6f,hy_pixel_width(m.depth)*0.25f);
    [loop]for(uint i=1;i<=12;i++){
        float t=len*float(i)/12;
        float4 clip=hy_project(12u,pos+HY_SUN.xyz*t);
        float2 q=hy_pixel(clip);
        if(clip.w<=0 || !hy_inside(q))break;
        uint2 at=uint2(q+0.5f);
        if(all(at==p))continue;
        float depth=TI_LOAD(gbuf,at).w;
        float dz=clip.w-depth;
        if(depth>0 && dz>bias && dz<thickness){
            float4 hit=TI_LOAD(receivers,hy_plane(at,3u));
            if(dot(hit.xyz-pos,m.g)>bias)return smoothstep(0.75f,1,float(i)/12);
        }
    }
    return 1;
}
// A pair of rays on a sloping plane can be far apart in depth. Find
// their support in world space, capped by both the local reuse spacing
// and the foreshortened pixel footprint. Reject separate parallel sheets.
#ifndef HY_NO_SECONDARY
bool hy_coplanar(uint2 p,HySurface m,uint2 q,HySurface other) {
    float3 pos=TI_LOAD(receivers,hy_plane(p,3u)).xyz;
    float3 delta=pos-TI_LOAD(receivers,hy_plane(q,3u)).xyz;
    float width=hy_pixel_width(m.depth);
    float pitch=asfloat(TI_RAW(21u).x);
    float view=dot(m.g,hy_unit(HY_CAMERA-pos,m.g));
    float extent=4*width*width/max(view*view,1.f/256.f);
    return dot(m.g,other.g)>=0.99f && abs(dot(m.g,delta))<0.15f*width &&
        dot(delta,delta)<max(25*width*width,min(pitch*pitch,extent));
}

bool hy_supports_reflection(uint2 p,HySurface m,uint2 q,HySurface other) {
    bool surface=m.row==other.row && m.slot==other.slot;
    bool coplanar=surface && hy_coplanar(p,m,q,other);
    float alignment=dot(m.n,other.n);
    float4 kernel=HY_SPEC_KERNEL;
    return surface && alignment>kernel.y && abs(other.metal-m.metal)<=kernel.w &&
        abs(other.rough-m.rough)<=kernel.z && hy_spatial_donor(other) &&
        (abs(other.depth-m.depth)<=2*hy_pixel_width(m.depth) ||
         (TI_RAW(23u).y==2u && m.depth<HY_NRD_RANGE && coplanar));
}
void hy_prepare(uint2 p,HySurface m) {
    uint id=p.x+p.y*HY_SIZE.x;
    bool glass=m.live>0 && m.transmit>0 && TI_RAW(20u).w>0;
    bool present=hy_trace_specular(m);
    uint2 anchor=hy_reflection_anchor(p);
    bool covered=false;
    if(present && any(p!=anchor)){
        HySurface first=hy_load(gbuf,anchor);
        covered=hy_supports_reflection(p,m,anchor,first);
        // A side pixel may borrow the other diagonal when it has independent support.
        if(!covered && hy_joint_filtered(m) && all((p&~1u)+1u<HY_SIZE) && any(p==anchor)){
            uint2 alt=anchor^1u;
            HySurface second=hy_load(gbuf,alt);
            if(hy_joint_filtered(second)){
                bool matches=hy_supports_reflection(p,m,alt,second);
                bool borrowed=hy_supports_reflection(alt,second,anchor,first);
                covered=matches && !borrowed;
            }
        }
    }
    bool spec=false;
    if(present){
        uint seed=hy_seed(p,0xa1c569afu);
        seed+=2u*0x9e3779b9u;
        // A skipped ray needs an active SDK and configured hit reconstruction.
        bool sparse=TI_RAW(23u).y==2u && HY_REPAIR_HITS && m.depth<HY_NRD_RANGE;
        float minimum=asfloat(TI_RAW(20u).z);
#if HY_ADAPTIVE_REFLECTION
        // Only opaque rough-reflection admission uses the live budget.
        // The existing anchor and REBLUR checks still protect isolated hits.
        minimum=asfloat(TI_RAW(33u).z);
#endif
        float rate=lerp(1,minimum,smoothstep(0.08f,sqrt(0.08f),m.rough));
        spec=!sparse || !covered || glass || hy_next(seed)<saturate((rate*4-1)/3);
    }
    if(hy_rear_candidate(m))hy_enqueue_transmission_receiver(id);
    if(TI_RAW(21u).w!=0u){
        if(spec || glass)hy_enqueue_optics(id|(glass?HY_GLASS:0u)|(spec?HY_SPEC:0u));
        else feedback_out[p]=float4(0,0,0,present?-1:0);
    }
}

#endif
void hy_ambient(uint2 p){
    HySurface m=hy_load(gbuf,p);
#ifndef HY_NO_SECONDARY
    hy_clear_irradiance(p);
    hy_prepare(p,m);
#endif
#if HY_PACK_SIGNAL
    hy_diff_signal(p,TI_LOAD(sunlight,hy_plane(p,2u)),m.depth);
#endif
    float4 r=asfloat(TI_RAW(5u));
    float ao=1,contact=1,vis=TI_LOAD(sunlight,p).w;
    if(m.live>0) {
        float3 origin=TI_LOAD(receivers,hy_plane(p,3)).xyz;
        ao=hy_gtao(p,origin,m,r.x);
        [branch] if(r.y>0)contact=hy_contact(p,origin,m,r.y,r.z);
#if HY_FILTERED
        // Apply the coverage of transmitting layers to the reconstructed
        // binary shadow. Only an opaque hit belongs to the binary mask.
        float filtered=TI_LOAD(hy_filtered,p).x;
        if(m.depth<HY_NRD_RANGE && isfinite(filtered))
            vis=saturate(filtered*filtered)*(vis>0 ? vis : 1);
#endif
    }
    TI_STORE(p,float4(ao,contact,min(vis,contact),any(hy_diffuse(m)>0)?1:0));
}
