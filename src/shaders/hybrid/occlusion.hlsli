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
#if !HY_FILTERED
float hy_key_filter(uint2 p,HySurface m,float3 origin,float vis){
    if(TI_RAW(23u).x!=1u || HY_SUN.w<=0)return vis;
    float width=hy_pixel_width(m.depth);
    float4 kernel=HY_SHADOW_KERNEL;
    int limit=int(kernel.x);
    float distance=TI_LOAD(sunlight,hy_plane(p,1u)).w;
    if(distance<=0)return vis;
    // A clear ray has no blocker distance. Estimate one from blockers
    // on this receiver, then normalize over *all* its valid rays. Skipping
    // clear-clear pairs selectively removes light from the lit edge.
    if(distance==HY_INF){
        [loop]for(int y=-limit;y<=limit;y++){
            [loop]for(int x=-limit;x<=limit;x++){
                int2 q=int2(p)+int2(x,y);
                if(any(q<0) || any(q>=int2(HY_SIZE)))continue;
                float t=TI_LOAD(sunlight,hy_plane(uint2(q),1u)).w;
                if(t>0 && t<distance && hy_receiver_weight(m,origin,uint2(q),width,kernel)>0)
                    distance=t;
            }
        }
        if(distance==HY_INF)return vis;
    }
    float radius=min(kernel.x,distance*asfloat(TI_RAW(4u).w)/max(width,1e-6f));
    if(radius<HY_MIN_PENUMBRA)return vis;
    float sum=vis,weight=1;
    [loop]for(int y=-limit;y<=limit;y++){
        [loop]for(int x=-limit;x<=limit;x++){
            int2 q=int2(p)+int2(x,y);
            if((x==0&&y==0) || any(q<0) || any(q>=int2(HY_SIZE)))continue;
            if(TI_LOAD(sunlight,hy_plane(uint2(q),1u)).w<=0)continue;
            float w=hy_receiver_weight(m,origin,uint2(q),width,kernel)*exp2(-kernel.w*float(x*x+y*y)/(radius*radius));
            sum+=TI_LOAD(sunlight,uint2(q)).a*w;
            weight+=w;
        }
    }
    return sum/weight;
}
#endif
// Allow depth to vary along the same sloping surface, but reject parallel
// sheets and large distances at grazing angles.
bool hy_coplanar(uint2 p,HySurface m,uint2 q,HySurface other,float limit) {
    float3 delta=TI_LOAD(receivers,hy_plane(p,3u)).xyz-TI_LOAD(receivers,hy_plane(q,3u)).xyz;
    float width=hy_pixel_width(m.depth);
    return dot(m.g,other.g)>=0.99f && abs(dot(m.g,delta))<0.15f*width &&
        dot(delta,delta)<limit*limit*width*width;
}
bool hy_job(uint2 p,HySurface m,out bool spec,out bool glass,out bool present) {
    glass=m.live>0 && m.transmit>0 && TI_RAW(20u).w>0;
    present=hy_trace_specular(m);
    spec=false;
    if(present){
        uint seed=hy_seed(p,0xa1c569afu);
        seed+=2u*0x9e3779b9u;
        // With a specular reconstruction kernel, enter the sparse regime
        // once the GGX slope reaches the sharp-surface roughness cutoff.
        bool filtered=TI_RAW(23u).y==2u && m.depth<HY_NRD_RANGE;
        float end=filtered ? sqrt(0.08f) : 0.55f;
        float rate=lerp(1,asfloat(TI_RAW(20u).z),smoothstep(0.08f,end,m.rough));
        // Keep a deterministic representative in every 2x2 group
        // even at minimum density. Never mark a skipped ray as black.
        uint2 representative=hy_probe_anchor(p);
        HySurface neighbor=hy_load(gbuf,representative);
        float4 kernel=HY_SPEC_KERNEL;
        bool covered=neighbor.row==m.row && neighbor.slot==m.slot &&
            dot(neighbor.n,m.n)>kernel.y && abs(neighbor.metal-m.metal)<=kernel.w &&
            abs(neighbor.rough-m.rough)<=kernel.z && hy_trace_specular(neighbor) &&
            (abs(neighbor.depth-m.depth)<=2*hy_pixel_width(m.depth) ||
             (filtered && hy_coplanar(p,m,representative,neighbor,5)));
        spec=(!covered || glass || TI_RAW(23u).y==0u || all(p==representative) || hy_next(seed)<saturate((rate*4-1)/3));
    }
    return spec||glass;
}
// For filtered diffuse transport the 2x2 representative may sit across a
// lattice boundary on the same surface. Test in the world-space footprint
// of this pixel, not by depth alone (especially on thin parallel sheets).
bool hy_same_surface(uint2 p,HySurface m,uint2 anchor,HySurface neighbor) {
    return m.row==neighbor.row && m.slot==neighbor.slot && dot(m.n,neighbor.n)>=0.95f &&
        hy_coplanar(p,m,anchor,neighbor,5);
}
bool hy_prepare(uint2 p,HySurface m) {
    uint id=p.x+p.y*HY_SIZE.x;
    bool spec,glass,present;
    bool active=hy_job(p,m,spec,glass,present);
    bool joint=spec && hy_joint(m);
    bool share=false;
    if(TI_RAW(0u).w!=0u){
        uint2 anchor=hy_probe_anchor(p);
        bool diffuse=any(hy_diffuse(m)>0);
        float pitch=asfloat(TI_RAW(21u).x);
        if(diffuse && any(anchor!=p)) {
            HySurface neighbor=hy_load(gbuf,anchor);
            bool filtered=TI_RAW(23u).w==2u && m.depth<HY_NRD_RANGE;
            share=any(hy_diffuse(neighbor)>0) && (filtered ?
                hy_same_surface(p,m,anchor,neighbor) : all(hy_home(p,pitch)==hy_home(anchor,pitch)));
        }
        if(diffuse && (!share||joint))
            hy_enqueue_probe(joint?id|HY_JOINT:id,(hy_seed(p,0xb3294a4u)&7u)==0u);
    }
    if(TI_RAW(21u).w!=0u && !joint){
        if(active)hy_enqueue_optics(id|(glass?HY_GLASS:0u)|(spec?HY_SPEC:0u));
        else feedback_out[p]=float4(0,0,0,present?-1:0);
    }
    return share;
}
void hy_ambient(uint2 p){
    HySurface m=hy_load(gbuf,p);
    bool share=hy_prepare(p,m);
#if HY_PACK_SIGNAL
    hy_diff_signal(p);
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
#else
        vis=hy_key_filter(p,m,origin,vis);
#endif
    }
    // Reuse this exact decision if the oriented cell is absent or full.
    TI_STORE(p,float4(ao,contact,min(vis,contact),any(hy_diffuse(m)>0)?(share?2:1):0));
}
