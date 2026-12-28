// Thin transparent layers, nested media and reflected paths share the
// same interface and visible-normal sampling code as full path tracing.
float3 hy_micro(HySurface m,float3 v,float2 xi) {
    if(m.rough<0.001f)return m.n;
    float3 t=hy_axis(m.n),b=cross(m.n,t);
    float s,c;sincos(2*HY_PI*xi.y,s,c);
    float3 h=ti_visible_normal(float3(dot(v,t),dot(v,b),max(1e-6f,dot(v,m.n))),
                               (m.rough*m.rough).xx,sqrt(xi.x)*float2(c,s));
    return hy_unit(t*h.x+b*h.y+m.n*h.z,m.n);
}
float hy_escape(HySurface m,float nv,float nl) {
    // Ratio of height-correlated G2 to the view-side G1 in the VNDF PDF.
    float a=m.rough*m.rough;float aa=a*a;
    float v=sqrt(aa+(1-aa)*nv*nv);
    float l=sqrt(aa+(1-aa)*nl*nl);
    return saturate(nl*(nv+v)/max(1.e-9f,nl*v+nv*l));
}
#if HY_SAMPLES && !HY_SOFTWARE
// When radiance is cheap to recover at a world hit, marching the whole
// depth buffer before also tracing the ray can cost more than the reuse.
// Check the projected hit against the *same* front-facing primitive.
// This cannot skip an occluder between the origin and the screen sample.
bool hy_screen_hit(uint2 p,float3 d,TiHit h,out float3 rgb) {
    rgb=0;
    uint steps=TI_RAW(20u).x;
    if(steps==0u || TI_RAW(24u).x==0u)return false;
    float4 clip=hy_project(12u,h.position);
    if(clip.w<=0)return false;
    float2 xy=hy_pixel(clip);
    if(!hy_inside(xy) || any(abs(xy-float2(p))>float(steps)))return false;
    uint2 q=uint2(xy+0.5f);
    if(TI_LOAD(receivers,hy_plane(q,3u)).w<=0)return false;
    uint2 face=uint2(TI_LOAD(receivers,hy_plane(q,1u)).xy);
    if(any(face!=uint2(h.obj,h.prim)))return false;
    HySurface n=hy_load(gbuf,q);
    if(dot(n.g,d)>=-0.1f || n.transmit>0 || n.metal>0.1f || (n.rough<0.35f&&n.live>0))return false;
    rgb=TI_LOAD(base_hdr,q).rgb;
    return true;
}
#else
bool hy_screen(uint2 p,float3 x,HySurface m,float3 d,uint steps,float offset,out float3 rgb,out float dist) {
    rgb=0;dist=0;
    if(steps==0u || TI_RAW(24u).x==0u)return false;
    // Project a ray segment to the screen. March with equal pixel spacing
    // and recover perspective-correct travel rather than linearizing depth.
    float4 a=hy_project(12u,x),b=hy_project(12u,x+d);
    float4 delta=b-a;
    float near=asfloat(TI_RAW(1u).x);
    float far=asfloat(TI_RAW(1u).y);
    float limit=delta.w<0?(near-a.w)/delta.w:(delta.w>0?(far-a.w)/delta.w:far);
    limit=min(limit,far);
    float4 end=a+delta*limit;
    if(end.w<near*0.99f||limit<=0)return false;
    float2 span=hy_pixel(end)-float2(p);
    float len=max(abs(span.x),abs(span.y));
    if(len<1)return false;
    float shell=asfloat(TI_RAW(5u).w);
    float bias=0.5f*m.depth/max(1.f,float(HY_SIZE.y)*asfloat(TI_RAW(22u).w));
    float prev=0;
    [loop]for(uint i=0u;i<steps;i++) {
        float f=(0.75f+float(i)+offset*0.5f)/len;
        if(f>1)break;
        float2 at=float2(p)+span*f;
        if(!hy_inside(at))break;
        uint2 q=uint2(at+0.5f);
        if(any(q==0u)||any(q+1u>=HY_SIZE))return false;
        // Test the cell's entire ray interval. A surface at the next
        // pixel can already be within the depth shell at this sample.
        // Using the previous and current sample positions as endpoints
        // then either misses the front half or rejects the next hit.
        float2 dxy=span/len;
        float2 center=float2(q)-float2(p);
        float2 exits=((center+sign(dxy)*0.5f)*sign(dxy))/max(abs(dxy),1e-9f);
        float exitPx=min(abs(dxy.x)>0?exits.x:len,abs(dxy.y)>0?exits.y:len);
        float te=min(exitPx/len,1);
        float t=limit*te*a.w/lerp(end.w,a.w,te);
        float depth=TI_LOAD(gbuf,q).w;
        float low=a.w+prev*delta.w;
        float high=a.w+t*delta.w;
        float before=prev;prev=t;
        if(depth<=0)continue;
        // A plane extrapolated from outside this cell's depth interval
        // cannot validate a screen hit. Leave it to scene traversal.
        if(depth>max(low,high)+shell || depth<min(low,high)-shell)continue;
        float3 pointPos=TI_LOAD(receivers,hy_plane(q,3u)).xyz;
        if(dot(pointPos-x,m.g)<bias)continue;
        HySurface n=hy_load(gbuf,q);
        float denom=dot(n.g,d);
        // No view-dependent reuse across a back face, a grazing contact
        // or a secondary mirror. A rejection goes to the exact same ray.
        if(denom>=-0.1f)return false;
        float hit=dot(n.g,pointPos-x)/denom;
        if(hit>t+1e-5f)continue;
        if(hit<=bias || hit<before-shell)return false;
        float4 actual=a+delta*hit;
        if(actual.w<=near || any(abs(hy_pixel(actual)-float2(q))>0.5001f))return false;
        if(n.transmit>0 || n.metal>0.1f || (n.rough<0.35f&&n.live>0))return false;
        rgb=TI_LOAD(base_hdr,q).rgb;
        dist=hit;
        return true;
    }
    return false;
}

#endif
#if HY_FILTERED
// Accept demodulated diffuse light only at the actual hit on the visible
// surface. View-dependent lighting still uses the outgoing reflection ray.
bool hy_visible_irradiance(TiHit h,HySurface m,out float3 lit){
    lit=0;
    if(m.live<=0 || m.transmit>0 || m.metal>0.1f || m.back>0 || m.rough<0.35f)return false;
    float4 clip=hy_project(12u,h.position);
    if(clip.w<=0||clip.w>=HY_NRD_RANGE)return false;
    float2 xy=hy_pixel(clip);
    if(!hy_inside(xy))return false;
    uint2 q=uint2(xy+0.5f);
    float4 receiver=TI_LOAD(receivers,hy_plane(q,3u));
    float3 delta=h.position-receiver.xyz;
    float width=2*clip.w/max(1.e-6f,float(HY_SIZE.y)*asfloat(TI_RAW(22u).w));
    if(receiver.w<=0 || dot(delta,delta)>4*width*width || abs(dot(delta,m.g))>0.25f*width)return false;
    HySurface n=hy_load(gbuf,q);
    if(n.depth<=0 || n.depth>=HY_NRD_RANGE || n.slot!=m.slot || n.row!=m.row ||
       dot(n.n,m.n)<0.98f || dot(n.g,m.g)<0.99f ||
       n.live<=0 || n.transmit>0 || n.metal>0.1f || n.rough<0.35f || n.back>0 || !any(hy_diffuse(n)>0))return false;
    float3 f=TI_LOAD(hy_filtered,q).rgb;
    if(!all(isfinite(f)))return false;
    lit=hy_diffuse(m)*max(0,f);
    return true;
}
#endif
// Reflection and transmission are complementary lobes of a single interface.
// Sample only the *next* transmission in a reflection. The emission and
// direct light of the current hit must survive even when the walk ends.
// Keep thin panes with >= 1/16 throughput in any channel, and never skip
// a closed medium transition, which may turn into total internal reflection.
float hy_survival(HySurface next,float3 beta) {
    float3 bound=beta*next.color*((1-next.metal)*next.transmit);
    return clamp(max(bound.r,max(bound.g,bound.b))*16,0.125f,1);
}
float3 hy_follow(uint2 p,TiHit h,HySurface m,float3 v,float3 micro,bool transmit,bool joint,
                 inout uint seed,out float distance,out float source) {
    float3 beta=1,result=0;
    TiMedia media=ti_media(1);
#if TI_POINT_PROGRAM
    media.region=ti_program_camera();
#endif
    float2 cone=ti_camera_cone(h.position);
    float sourceRoughness=m.rough;
    bool stochastic=!transmit && TI_RAW(23u).y==2u && TI_RAW(23u).z!=0u &&
        m.depth<HY_NRD_RANGE && asfloat(TI_RAW(20u).z)<1;
#if HY_CONTINUE
    // Only a standalone opaque reflection passed the first roulette
    // decision. Glass primaries and joint probes queued before the draw.
    bool replay=!joint && m.transmit==0;
#endif
    bool reflected=!transmit;
    distance=0;
    source=0;
    uint maxCross=TI_RAW(20u).w;
    uint crossed=0;
#if HY_REFLECT_FIRST
    // Keep the one-hit case free of nested-medium state. A reflected ray
    // that needs more interfaces restarts from its original pixel and seed.
    [unroll]for(uint step=0;step<1u;step++) {
#else
    [loop]for(uint step=0;step<=maxCross;step++) {
#endif
        float nv=saturate(dot(m.n,v)),vh=saturate(dot(v,micro));
        bool front=(m.boundary&1u)!=0u,volume=(m.boundary&2u)!=0u;
        TiInterface edge=ti_surface_boundary(media,h.obj,front,m.eta,volume,float((m.boundary&4u)<<2u));
        float eta=edge.from_ior/edge.to_ior;
        float cosT;
        float f=ti_glass_fresnel(volume?vh:nv,eta,cosT);
        float3 d;
        bool through=transmit||step>0;
        bool embedded=media.depth>0u;
        if(through) {
            if(crossed>=maxCross)break;
            bool tir=volume && cosT==0 && eta>1;
            if(tir) {
                // The primary reflection branch already carries this energy.
                if(step==0u)break;
                through=false;
                reflected=true;
                d=reflect(-v,micro);
            }else{
                d=volume?refract(-v,micro,eta):-v;
                if(dot(d,m.g)>=0 || !ti_cross(media,edge,h.obj))break;
                beta*=(1-m.metal)*m.transmit*(1-f)*m.color;
#if TI_POINT_PROGRAM
                media.region=ti_program_cross(media.region,uint(m.row),front);
#endif
                crossed++;
            }
        }else{
            d=reflect(-v,micro);
            float nl=dot(m.n,d);
            if(nl<=0 || dot(d,m.g)<=0)break;
            float3 F=lerp(hy_fresnel(m.f0,vh),f.xxx,(1-m.metal)*m.transmit);
            beta*=joint&&step==0u ? hy_cos_weight(m,v,d):F*hy_escape(m,nv,nl);
        }
        if(!any(beta>0) || dot(d,d)<0.5f)break;
        d=normalize(d);
        float3 origin=ti_scatter_origin(h,through,volume,v,embedded);
        float3 screenColor=0;
        float len=0;
        bool screen=false;
        bool screenEligible=!through && step==0u && !volume && !joint;
        TiHit next=(TiHit)0;
#if HY_SAMPLES && !HY_SOFTWARE
        bool found=hy_closest(origin,d,uint2(h.obj,h.prim),m.g,next);
        len=found?next.t:HY_INF;
        if(screenEligible){
            seed+=0x9e3779b9u;
            if(found)screen=hy_screen_hit(p,d,next,screenColor);
        }
#else
        if(screenEligible)
            screen=hy_screen(p,origin,m,d,TI_RAW(20u).x,hy_next(seed),screenColor,len);
        bool found=false;
        if(!screen) {
            found=hy_closest(origin,d,uint2(h.obj,h.prim),m.g,next);
            len=found?next.t:HY_INF;
        }
#endif
        if(step==0u){
            distance=len;
            source=screen?1:(found?2:3);
        }
#if TI_POINT_PROGRAM
#ifdef TI_POINT_REFLECTION
        if(reflected && TI_POINT_REFLECTION)
            ti_program_reflection(media.region,origin,d,len,beta,result);
#endif
        ti_program_segment(media.region,false,origin,d,len,p,step,beta,result);
#endif
        if(media.depth>0u)beta*=ti_beer(ti_volume(media),len,true);
        if(screen){result+=beta*screenColor;break;}
        if(!found){result+=beta*hy_sky(d);break;}
        cone=ti_advance_cone(cone,len,m.rough*m.rough,through?eta:1);
        h=next;
        v=-d;
        m=hy_decode(h,v,false,cone.x);
        bool follow=m.live>0 && m.transmit>0 && m.metal<1 && step<maxCross;
        float probability=1;
        if(stochastic && follow && (m.boundary&2u)==0u){
            probability=hy_survival(m,beta);
            uint choice=hy_seed(p,0x3cb4fe91u+step*0x2c1b3c6du);
#if HY_CONTINUE
            if(!replay || step>0u)
#endif
                follow=hy_next(choice)<probability;
        }
#if HY_REFLECT_FIRST
        if(follow){
            hy_defer((p.x+p.y*HY_SIZE.x)|HY_SPEC);
            break;
        }
#endif
        result+=beta*m.emission;
        if(m.live<=0)break;
        bool knownDiffuse=false;
#if HY_FILTERED
        float3 lit;
        if(!through && step==0u && sourceRoughness<0.35f && TI_RAW(20u).x>0u && TI_RAW(24u).x!=0u){
            knownDiffuse=hy_visible_irradiance(h,m,lit);
            if(knownDiffuse)result+=beta*lit;
        }
#endif
        result+=beta*hy_one_light(m,h.position,v,uint2(h.obj,h.prim),seed,knownDiffuse);
        if(!follow)break;
        beta/=probability;
        micro=hy_micro(m,v,hy_draw(seed));
    }
    return hy_clean(result);
}
void hy_shade(uint2 p,bool spec,bool glass,bool joint) {
    float3 r=0,t=0;
    float hit=0,source=0;
    HySurface m=hy_load(gbuf,p);
    float4 f=TI_LOAD(receivers,hy_plane(p,1u));
    TiHit h=(TiHit)0;
    h.obj=uint(f.x);h.prim=uint(f.y);h.uv=f.zw;
    h.normal=m.g;h.position=TI_LOAD(receivers,hy_plane(p,3u)).xyz;
    h.t=TI_LOAD(receivers,p).w;
    float3 v=normalize(HY_CAMERA-h.position);
    uint seed=hy_seed(p,0xa1c569afu);
    float3 micro=hy_micro(m,v,hy_draw(seed));
    // The third random dimension selects the sparse ray in hy_job.
    if(spec)seed+=0x9e3779b9u;
    if(joint) {
        seed=hy_seed(p,0x8ca02747u);
        float2 u=hy_draw(seed);
        float3 d=hy_cone(m.n,sqrt(1-u.y),u.x);
        micro=hy_unit(v+d,m.n);
    }
    // In Beauty, transmitted highlights would bypass specular reconstruction
    // entirely if the separate diagnostic layer were added after the filter.
    // Preserve independent optical AOVs and the unfiltered fallback.
    bool combined=spec && glass && TI_RAW(23u).z!=0u && TI_RAW(23u).y==2u && m.depth<HY_NRD_RANGE;
    float transHit=0;
    uint first=spec?0u:1u,last=glass?1u:0u;
    float probability=1;
    // Mirror-like interfaces and full density keep both paths. For a rough
    // interface choose one lobe using an independent dimension. Both have
    // support even when the view-normal estimate misses a microfacet or TIR.
    if(combined && m.rough>=0.08f && asfloat(TI_RAW(20u).z)<1){
        float refl=ti_luma(hy_fresnel(m.f0,saturate(dot(m.n,v))));
        float trans=(1-m.metal)*m.transmit*ti_luma(m.color)*(1-refl);
        float q=clamp(refl/max(1.e-8f,refl+trans),0.08f,0.92f);
        uint choice=hy_seed(p,0xfabc120bu);
        first=hy_next(choice)<q?0u:1u;
        last=first;
        probability=first==0u?q:1-q;
    }
    [loop]for(uint branch=first;branch<=last;++branch){
        float len,kind;
        float3 value=hy_follow(p,h,m,v,micro,branch==1u,joint,seed,len,kind);
        if(branch==0u){ r=value;hit=len;source=kind; }
        else { t=value;transHit=len; }
    }
    if(combined){
        if(ti_luma(t)>ti_luma(r))hit=transHit;
        r=(r+t)/probability;
        t=0;
    }
    feedback_out[p]=hy_reflected(r,hit,source);
    if(glass)TI_STORE(p,float4(t,0));
}
void hy_optics(uint2 launch) {
    uint index=hy_task_index(launch);
#if HY_CONTINUE
    if(index>=next_queue.Load(12u))return;
    uint item=next_queue.Load(16u+4u*index);
#else
    if(index>=next_queue.Load(8u))return;
    uint item=next_queue.Load(16u+4u*(HY_SIZE.x*HY_SIZE.y+index));
#endif
    uint2 p=hy_coord(item&HY_PIXEL_MASK);
    // No flags denotes a joint probe which reached another interface.
    bool resume=(item&(HY_GLASS|HY_SPEC))==0u;
#if HY_REFLECT_FIRST
    // The joint cosine query already classified its hit as transmissive.
    // Send it straight to the medium walker instead of querying it twice.
    if((item&HY_GLASS)!=0u || resume) {
        hy_defer(item);
        TI_STORE(p,float4(0,0,0,0));
        return;
    }
    hy_shade(p,true,false,false);
#else
    hy_shade(p,resume||(item&HY_SPEC)!=0u,(item&HY_GLASS)!=0u,resume);
#endif
}
