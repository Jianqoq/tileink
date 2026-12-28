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
        bool close=depth<=max(low,high)+shell && depth>=min(low,high)-shell;
        float3 pointPos=TI_LOAD(receivers,hy_plane(q,3u)).xyz;
        if(dot(pointPos-x,m.g)<bias)continue;
        HySurface n=hy_load(gbuf,q);
        float denom=dot(n.g,d);
        // No view-dependent reuse across a back face, a grazing contact
        // or a secondary mirror. A rejection goes to the exact same ray.
        if(denom>=-0.1f) {
            if(close)return false;
            continue;
        }
        float hit=dot(n.g,pointPos-x)/denom;
        if(hit>t+1e-5f)continue;
        if(hit<=bias || hit<before-shell) {
            if(close)return false;
            continue;
        }
        float4 actual=a+delta*hit;
        if(actual.w<=near || any(abs(hy_pixel(actual)-float2(q))>0.5001f)) {
            if(close)return false;
            continue;
        }
        if(n.transmit>0 || n.metal>0.1f || (n.rough<0.35f&&n.live>0))return false;
        rgb=TI_LOAD(base_hdr,q).rgb;
        dist=hit;
        return true;
    }
    return false;
}

// Use a short deterministic transmission chain. Reflection and transmission
// are complementary lobes of a single interface, never both full energy.
float3 hy_follow(uint2 p,TiHit h,HySurface m,float3 v,float3 micro,bool transmit,
                 inout uint seed,out float distance,out float source) {
    float3 beta=1,result=0;
    TiMedia media=ti_media(1);
#if TI_POINT_PROGRAM
    media.region=ti_program_camera();
#endif
    float2 cone=ti_camera_cone(h.position);
    bool reflected=!transmit;
    distance=0;
    source=0;
    uint maxCross=TI_RAW(20u).w;
    uint crossed=0;
    [loop]for(uint step=0;step<=maxCross;step++) {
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
            beta*=F*hy_escape(m,nv,nl);
        }
        if(!any(beta>0) || dot(d,d)<0.5f)break;
        d=normalize(d);
        float3 origin=ti_scatter_origin(h,through,volume,v,embedded);
        float3 screenColor=0;
        float len=0;
        bool screen=false;
        if(!through && step==0 && !volume)
            screen=hy_screen(p,origin,m,d,TI_RAW(20u).x,hy_next(seed),screenColor,len);
        TiHit next=(TiHit)0;
        bool found=false;
        if(!screen) {
            found=ti_closest_from(origin,d,0,HY_INF,8u,uint2(h.obj,h.prim),next);
            len=found?next.t:HY_INF;
        }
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
        result+=beta*m.emission;
        if(m.live<=0)break;
        result+=beta*hy_one_light(m,h.position,v,uint2(h.obj,h.prim),seed);
        if(m.transmit<=0 || m.metal>=1)break;
        micro=hy_micro(m,v,hy_draw(seed));
    }
    return hy_clean(result);
}
void hy_optics(uint2 p) {
    float3 r=0,t=0;
    float hit=0,source=0;
    HySurface m=hy_load(gbuf,p);
    bool spec=hy_trace_specular(m);
    bool glass=m.live>0 && m.transmit>0 && TI_RAW(20u).w>0;
    if(spec || glass){
        float4 f=TI_LOAD(receivers,hy_plane(p,1u));
        TiHit h=(TiHit)0;
        h.obj=uint(f.x);h.prim=uint(f.y);h.uv=f.zw;
        h.normal=m.g;h.position=TI_LOAD(receivers,hy_plane(p,3u)).xyz;
        h.t=TI_LOAD(receivers,p).w;
        float3 v=normalize(HY_CAMERA-h.position);
        uint seed=hy_seed(p,0xa1c569afu);
        float3 micro=hy_micro(m,v,hy_draw(seed));
        if(spec){
            float rate=lerp(1,asfloat(TI_RAW(20u).z),smoothstep(0.08f,0.55f,m.rough));
            // Keep a deterministic representative in every 2x2 group
            // even at minimum density. Never mark a skipped ray as black.
            uint phase=hy_hash(HY_FRAME^hy_hash((p.x>>1)+(p.y>>1)*HY_SIZE.x))&3u;
            uint lane=(p.x&1u)|((p.y&1u)<<1u);
            uint2 representative=(p&~1u)+uint2(phase&1u,phase>>1u);
            HySurface neighbor=hy_load(gbuf,min(representative,HY_SIZE-1u));
            float4 kernel=HY_SPEC_KERNEL;
            bool covered=all(representative<HY_SIZE) && neighbor.row==m.row && neighbor.slot==m.slot &&
                dot(neighbor.n,m.n)>kernel.y && abs(neighbor.metal-m.metal)<=kernel.w &&
                abs(neighbor.rough-m.rough)<=kernel.z && hy_trace_specular(neighbor) &&
                abs(neighbor.depth-m.depth)<=4*m.depth/max(1.f,float(HY_SIZE.y)*asfloat(TI_RAW(22u).w));
            if(!covered || glass || TI_RAW(23u).y==0u || lane==phase || hy_next(seed)<saturate((rate*4-1)/3))
                r=hy_follow(p,h,m,v,micro,false,seed,hit,source);
            else hit=-1;
        }
        if(glass){
            float ignored,kind;
            t=hy_follow(p,h,m,v,micro,true,seed,ignored,kind);
        }
    }
    TI_STORE(p,float4(r,hit));
    TI_STORE(hy_plane(p,1u),float4(t,source));
}
