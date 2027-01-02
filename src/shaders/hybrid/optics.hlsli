#if HY_DEFER_MATTE || HY_FINISH_MATTE
#define HY_MATTE_BASE (HY_IR_BASE+HY_REUSE_SLOTS*HY_IR_STRIDE+36u)
#define HY_MATTE_BYTES 112u
#define HY_MATTE_CAPACITY TI_RAW(5u).x
// The front counter of the rear receiver list is unused. This path also
// runs only with filtering off, so it cannot overlap a receiver dispatch.
#define HY_MATTE_COUNT 0u
#endif

#if !HY_FINISH_MATTE
#if HY_SAMPLES && !HY_SOFTWARE
// When radiance is cheap to recover at a world hit, marching the whole
// depth buffer before also tracing the ray can cost more than the reuse.
// Check the projected hit against the *same* front-facing primitive.
// This cannot skip an occluder between the origin and the screen sample.
bool hy_screen_hit(uint2 p,float3 d,TiHit h,out float3 rgb) {
    rgb=0;
    uint steps=HY_SCREEN_STEPS;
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
    float3 f=hy_unpack_reblur(TI_LOAD(hy_filtered,q).rgb);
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
// D103. A route records the secondary glass interfaces that reflected.
// Route zero transmits whenever possible. Replaying a prefix enables a
// bounded split without a separate media stack and hit record per child.
#define HY_SPLIT_GLASS (HY_ENCLOSED && !HY_REFLECT_FIRST)
bool hy_split_glass(HySurface m) {
    return (m.boundary&2u)!=0u && m.transmit>0 && m.metal<1 && hy_trace_specular(m);
}
#if HY_DEFER_MATTE
// Keep the two diffuse segments, but group their execution after the
// interface walk. See Laine et al. and the lamp-town wavefront experiment.
bool hy_defer_matte(uint2 p,TiHit h,HySurface m,float3 v,uint layers,
                    float3 beta,float3 direct,float3 partial) {
#if defined(__spirv__)
    // The optical walker reaches this point under divergent control flow.
    // Reserve per invocation without relying on subgroup reconvergence.
    uint index;
    next_queue.InterlockedAdd(HY_MATTE_COUNT,1u,index);
#else
    uint count=WaveActiveCountBits(true),rank=WavePrefixCountBits(true),start=0;
    if(WaveIsFirstLane())next_queue.InterlockedAdd(HY_MATTE_COUNT,count,start);
    uint index=WaveReadLaneFirst(start)+rank;
#endif
    if(index>=HY_MATTE_CAPACITY)return false;
    uint offset=HY_MATTE_BASE+index*HY_MATTE_BYTES;
    next_queue.Store4(offset,uint4(asuint(h.position),h.obj));
    next_queue.Store4(offset+16u,uint4(asuint(m.g),h.prim));
    next_queue.Store4(offset+32u,uint4(asuint(m.n),p.x+p.y*HY_SIZE.x));
    next_queue.Store4(offset+48u,asuint(float4(hy_diffuse(m),partial.x)));
    float3 matte=hy_matte_weight(m,saturate(dot(m.n,v)));
    next_queue.Store4(offset+64u,asuint(float4(matte,partial.y)));
    next_queue.Store4(offset+80u,asuint(float4(beta,partial.z)));
    next_queue.Store4(offset+96u,uint4(asuint(direct),layers));
    return true;
}
#endif
float3 hy_follow_one(uint2 p,TiHit h,HySurface m,float3 v,float3 micro,bool transmit,bool joint,bool sampledSheet,
                 bool rearOwned,uint route,inout uint pending,out float3 sharp,
                 inout uint seed,out float distance,out float source,out float2 link,out float2 receiverResponse
#if HY_DISPERSION
                 ,uint band,out bool dispersed
#endif
                 ) {
#if HY_DISPERSION
    dispersed=false;
#endif
    sharp=0;
    uint split=1u;
    uint rearSeed=hy_seed(p,0xa1c569afu)+2u*0x9e3779b9u;
    link=0;
    receiverResponse=0;
    bool mirrorResponse=!transmit && !joint && hy_mirror_demodulation(m);
    bool reuse=hy_reuse_receiver(m);
#if HY_SEPARATE_TRANSMISSION
    reuse=reuse || (transmit && hy_rear_candidate(m));
#endif
    // A straight thin sheet has a deterministic second hit, even when
    // its front reflection is stochastic. Curved/refraction paths and
    // stochastically selected branches cannot use this signal.
    bool straight=transmit && reuse && (m.boundary&6u)==0u;
    // D93. No random direction, visibility draw or sampled lobe is
    // allowed in a chain whose directly seen light bypasses REBLUR.
    bool exact=reuse && hy_delta(m) && !joint && !sampledSheet;
    bool mirror=ti_luma(m.f0)>0.5f;
    float3 beta=1,result=0;
#if HY_ENCLOSED
    TiMedia media=hy_camera_volumes();
#if HY_DISPERSION
    dispersed=hy_band_stack(media,band);
#endif
#else
    TiMedia media=ti_media(1);
#endif
#if TI_POINT_PROGRAM
    media.region=ti_program_camera();
#endif
    float2 cone=ti_camera_cone(h.position);
    float sourceRoughness=m.rough;
#if HY_LOCAL_SAMPLES
    float3 firstPos=h.position;
    bool separate=joint && hy_local_receiver(m);
#endif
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
    // A closed layer has up to two crossings. A reflected step does
    // not enter a layer. Bound internal turns independently so a trapped
    // ray cannot cycle forever (D90).
    uint maxStep=HY_OPTICAL_BOUNCES-1u;
    uint crossed=0;
    bool openRefraction=transmit && (m.boundary&6u)==6u;
    bool refracted=transmit && (m.boundary&6u)==2u;
    bool mayReflectAfterSolid=refracted && m.rough<0.001f;
    bool reflectNext=false;
#if HY_REFLECT_FIRST
    // Keep the one-hit case free of nested-medium state. A reflected ray
    // that needs more interfaces restarts from its original pixel and seed.
    [unroll]for(uint step=0;step<1u;step++) {
#else
    [loop]for(uint step=0;step<=maxStep;step++) {
#endif
        float nv=saturate(dot(m.n,v)),vh=saturate(dot(v,micro));
        bool front=(m.boundary&1u)!=0u,volume=(m.boundary&2u)!=0u;
#if HY_DISPERSION
        if(volume){
            float spread=read_image(0,int2(3,uint(m.row))).w;
            m.eta=ti_band_ior(m.eta,spread,band);
            dispersed=dispersed || spread!=0;
        }
        // A shared cell and response would conflate distinct receiver
        // points. Retain those terms in the current band's estimate.
        if(dispersed){reuse=false;straight=false;mirrorResponse=false;}
#endif
        TiInterface edge=hy_boundary(media,h.obj,m);
        float eta=edge.from_ior/edge.to_ior;
        float cosT;
        float f=ti_glass_fresnel(volume?vh:nv,eta,cosT);
        // Match ti_interface_f. A thin sheet stands in for both boundaries
        // and their internal reflections. A volume or a single oriented
        // interface already has its own refraction event.
        if(edge.op==0u)f=2*f/(1+f);
        float3 d;
        bool through=(transmit||step>0) && !reflectNext;
        reflectNext=false;
#if HY_SPLIT_GLASS
        if(step!=0u && through && f>0 && f<1 && hy_split_glass(m)) {
            // At most eight walks per primary lobe. TIR and matched
            // interfaces cost an event but do not consume a split.
            if(split<8u) {
                // A longer continuation can only be created after the
                // last requested reflection, never on a shared prefix.
                if(split>route)pending|=1u<<(route|split);
                if((route&split)!=0u) {
                    through=false;
                    reflected=true;
                    rearOwned=false;
                    if(route<2u*split) {
                        // The parent already counted every source on this
                        // prefix, including volume scattering and emission.
                        result=0;
                        sharp=0;
                        link=0;
                    }
                    // The shared prefix must replay the same microfacets
                    // even when this route schedules a later reflection.
                    seed=hy_hash(seed^(route&(2u*split-1u)));
                }
                split*=2u;
            }else {
                // Beyond three decisions sample one of the two lobes to
                // bound the work. Keep the actual branch probability.
                float r=ti_luma(hy_interface(m,vh,m.transmit,f));
                float t=(1-m.metal)*m.transmit*(1-f)*ti_luma(m.color);
                float q=r/max(1.e-30f,r+t);
                through=hy_next(seed)>=q;
                beta/=(through?1-q:q);
                reflected=reflected || !through;
                rearOwned=rearOwned && through;
                exact=false;
            }
        }
#endif
        bool embedded=media.depth>0u;
        if(through) {
            bool tir=volume && cosT==0 && eta>1;
            if(tir) {
                // The primary reflection branch already carries this energy.
                if(step==0u)break;
                through=false;
                reflected=true;
                d=reflect(-v,micro);
            }else{
                uint charge=edge.op==2u?0u:1u;
                if(crossed+charge>maxCross)break;
                d=volume?refract(-v,micro,eta):-v;
                if(dot(d,m.g)>=0 || !ti_cross(media,edge,h.obj))break;
                beta*=(1-m.metal)*m.transmit*(1-f)*m.color;
#if TI_POINT_PROGRAM
                media.region=ti_program_cross(media.region,uint(m.row),front);
#endif
                crossed+=charge;
            }
        }else{
            // Joint probes pass their original direction. A half-vector
            // round trip can move a grazing ray to another primitive.
            d=joint&&step==0u?micro:reflect(-v,micro);
            float nl=dot(m.n,d);
            if(nl<=0 || dot(d,m.g)<=0)break;
            float3 F=hy_interface(m,vh,m.transmit,f);
            beta*=joint&&step==0u ? hy_cos_weight(m,v,d)*hy_joint_weight(m,v,d):F*hy_escape(m,nv,nl);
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
            screen=hy_screen(p,origin,m,d,HY_SCREEN_STEPS,hy_next(seed),screenColor,len);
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
        if(media.depth>0u){
            TiVolume fog=ti_volume(media);
#if HY_VOLUME
            result+=beta*hy_scatter_segment(media,fog,origin,d,len,hy_hash(seed^0x17629ffbu),maxStep-step);
#endif
            beta*=ti_beer(fog,len,true);
        }
        if(screen){result+=beta*screenColor;break;}
        if(!found){result+=beta*hy_sky(d);break;}
        cone=ti_advance_cone(cone,len,m.rough*m.rough,through?eta:1);
        float3 frontResponse=straight && step==0u?hy_interface(m,nv,m.transmit,f):0;
        h=next;
        v=-d;
        m=hy_decode(h,v,false,cone.x);
        // Demodulate the receiver visible through a delta reflection (NRD
        // material factoring, D1). Keep emission and sharp peaks in radiance.
        // D106. The combined guide needs the first transmitted receiver's
        // diffuse share. Use the otherwise unused transmission response.
        // Directly visible emitters retain the directional footprint.
        if(transmit && sourceRoughness>=0.08f && step==0u && m.transmit==0 && !any(m.emission>0)){
            float matteLight=ti_luma(hy_diffuse(m));
            receiverResponse.x=matteLight/max(1.e-6f,matteLight+ti_luma(m.f0));
        }
        if(mirrorResponse && step==0u && m.live>0 && m.transmit==0 &&
           m.rough>=0.08f && m.back==0 && !any(m.emission>0)) {
            receiverResponse=float2(hy_mirror_key(h.obj,m.n),hy_pack_response(hy_diffuse(m)+m.f0));
        }
        bool follow=m.live>0 && m.transmit>0 && m.metal<1 && step<maxStep;
        float probability=1;
        if(sampledSheet && step==0u){
            probability=rcp(float(HY_SHEET_PERIOD));
        }else if(stochastic && follow && (m.boundary&2u)==0u){
            probability=hy_survival(m,beta);
            uint choice=hy_seed(p,0x3cb4fe91u+step*0x2c1b3c6du);
#if HY_CONTINUE
            if(!replay || step>0u)
#endif
                follow=hy_next(choice)<probability;
        }
#if HY_REFLECT_FIRST
        if(follow){
            hy_resume((p.x+p.y*HY_SIZE.x)|HY_SPEC);
            break;
        }
#endif
#if HY_SPLIT_GLASS
        if(rearOwned) {
            // The probe already integrated the all-transmission path.
            // Replay its normals for the prefix and add only child lobes.
            if(!follow)break;
            micro=hy_micro(m,v,hy_draw(rearSeed));
            continue;
        }
#endif
        bool local=straight && step==0u && m.transmit==0;
        float3 emission=beta*m.emission;
#if HY_LOCAL_SAMPLES
        if(separate && step==0u && any(emission>0))emission*=hy_residual(h.obj,firstPos);
#endif
        // Reuse each lobe's two record words only when the endpoint
        // has no competing response. Keep stochastic light in the filter.
        bool emitter=!any(hy_diffuse(m)+m.f0>0) && m.transmit==0;
        if((local || (exact && emitter)) && any(emission>0)) {
#if HY_SPLIT_GLASS || HY_DISPERSION
            if(!local){
                sharp+=emission;
                emission=0;
            }else
#endif
            {
                float2 packed=hy_link(HY_IR_BASE,emission);
                if(packed.x>0) {
                    link=float2(-float(uint(packed.x)>>17u),packed.y);
                    emission=0;
                }
            }
        }
        result+=emission;
        if(m.live<=0)break;
        // Follow the delta lobe after exiting the dielectric (S5, D57).
        // The next ray can reenter the solid. Keep it on this walker so
        // the same medium stack and interface budget still apply.
        bool solidReflection=mayReflectAfterSolid && step<maxStep && media.depth==0u &&
            m.metal==1.f && m.transmit==0 && m.rough<0.001f &&
            dot(m.n,v)>0 && dot(m.g,reflect(-v,m.n))>0;
        if(local && link.x==0 && any(hy_diffuse(m)+m.f0>0)) {
            // Factor out both lobes of the displayed pixel. Including the
            // pane Fresnel keeps black receivers from erasing reflections.
            float3 response=frontResponse+beta*(hy_diffuse(m)+hy_interface(m,abs(dot(m.n,v))));
            // Two 9-bit coordinates, hemisphere and four bits of roughness
            // fit in the 23 bits remaining after the response tag. REBLUR
            // expects the specular width, not the width of diffuse light.
            uint2 uv=uint2(saturate(hy_planar(m.n))*511+0.5f);
            float weightBehind=ti_luma(beta*(hy_diffuse(m)+m.f0));
            float weight=ti_luma(frontResponse);
            float rough=lerp(sourceRoughness,m.rough,weightBehind/max(1.e-6f,weightBehind+weight));
            uint normal=uv.x|(uv.y<<9u)|(uint(m.n.z<0)<<18u)|(uint(saturate(rough)*15+0.5f)<<19u);
            link=float2(HY_RESPONSE_TAG-float(normal),hy_pack_response(response));
        }
        bool knownDiffuse=false;
#if HY_FILTERED
        float3 lit;
        if(!through && step==0u && sourceRoughness<0.35f && HY_SCREEN_STEPS>0u && TI_RAW(24u).x!=0u){
            knownDiffuse=hy_visible_irradiance(h,m,lit);
            if(knownDiffuse)result+=beta*lit;
        }
#endif
        float3 irradiance;
        // An image seen in a sharp mirror can itself be a glossy reflection.
        // Continue the dominant glossy lobe. Keep virtual lights in NEE.
        // Count visible emitters along this lobe only once, on the new ray.
        bool allowGlossy=HY_CAMERA_LIMIT==0u || step+1u<HY_CAMERA_LIMIT;
        bool glossy=allowGlossy && sourceRoughness<0.08f && (!transmit || local) && step==0u && m.transmit==0 && hy_trace_specular(m)
            && hy_narrow_specular(m) && ti_luma(m.f0)>=ti_luma(hy_diffuse(m));
        bool terminal=false;
#if !HY_SAMPLES
        // When the first reflection sees a glossy opaque surface, a power
        // draw for an emissive triangle can miss a narrow lobe. Connect it
        // through its visible normals. Keep the original diffuse light draw.
        terminal=allowGlossy && !through && reuse && !glossy && m.transmit==0 && hy_trace_specular(m) &&
                 settings.region.z>settings.features.w && media.depth==0u;
#endif
        // A dominant glossy lobe does not make the base black. A mirror
        // can reveal a surface which has no primary diffuse probes.
        bool mixedReflection=glossy && !transmit && !knownDiffuse && reuse && media.depth==0u &&
                  m.back==0 && any(hy_diffuse(m)>0);
        glossy=glossy || terminal;
        bool matte=local && !glossy && any(hy_diffuse(m)>0) && media.depth==0u;
        bool traceEmitters=false;
#if !HY_SAMPLES
        // Without a directionally resampled pool, a tiny luminous triangle
        // may carry a very large inverse probability. Sample its solid angle
        // with the BSDF continuation instead of a second competing estimate.
        traceEmitters=matte && settings.region.z>settings.features.w;
#endif
        // A sharp reflection can reveal receivers absent from the primary
        // reservoir. Choose a proposal at this hit and keep the shadow budget.
        bool reflectedReceiver=!through && step==0u && sourceRoughness<0.08f;
        bool traced=glossy || solidReflection;
#if HY_SPLIT_GLASS
        // A surviving branch now samples visible emitters with the
        // reflection lobe. Leave analytic sources with NEE.
        traced=traced || (follow && hy_split_glass(m));
#endif
        float3 direct;
#if HY_CONTINUE && HY_SAMPLES && HY_SPLIT_GLASS && !TI_POINT_PROGRAM && !HY_DISPERSION
        bool prefix=follow && split<=route;
#if HY_VOLUME
        prefix=prefix && (media.depth==0u || ti_volume(media).rate<=0);
#endif
        // A replay will discard the parent lighting at the requested split.
        // hy_sample_light advances two sun and four pooled-light dimensions.
        if(prefix){
            if(any(HY_RADIANCE>0))seed+=2u*0x9e3779b9u;
            if(settings.region.z>0u)seed+=4u*0x9e3779b9u;
            irradiance=0;
            direct=0;
        }else
#endif
#if HY_VOLUME
        if(media.depth>0u && ti_volume(media).rate>0)
            direct=hy_volume_surface(media,h,m,v,seed,traced,irradiance);
        else
#endif
            direct=hy_sample_light(m,h.position,v,uint2(h.obj,h.prim),seed,knownDiffuse,
                                     irradiance,traced,traceEmitters,reflectedReceiver);
        bool enclosed=false;
#if HY_ENCLOSED
        enclosed=TI_RAW(0u).w!=0u && (media.depth>0u || (refracted && crossed>0u));
        // One irradiance value per world cell cannot encode a changing
        // normal or the media enclosing a particular point (D89).
        if(enclosed && !knownDiffuse && !follow && m.transmit==0 && any(hy_diffuse(m)>0) && m.back==0) {
            float unusedT;
            // D106. The rough interface cannot use one deterministic
            // replacement guide. Stratify the diffuse continuation in
            // angle and squared disk radius. Keep the camera, direct
            // lighting and all sharp-interface samples unchanged.
            uint strata=(transmit && sourceRoughness>=0.08f && media.depth>0u)?4u:1u;
            float3 estimate=0;
            [loop]for(uint stratum=0u;stratum<strata;stratum++){
                uint quadrant=strata==1u?0u:stratum+1u;
                uint sampleSeed=hy_seed(p,0x936a870cu+stratum*0x9e3779b9u);
#if HY_DISPERSION
                estimate+=hy_embedded_band(h,m,v,media,sampleSeed,maxCross-crossed,unusedT,
                                            false,band,dispersed,quadrant);
#else
                estimate+=hy_embedded(h,m,v,media,sampleSeed,maxCross-crossed,unusedT,false,quadrant);
#endif
            }
            direct+=hy_diffuse(m)*(estimate/float(strata));
        }
#endif
        uint address=0;
        // Only the original branch has space for an irradiance link.
        // Side paths retain their own unmodified direct estimates.
        if(route==0u && reuse && !enclosed && !local && !knownDiffuse && !follow && any(hy_diffuse(m)>0) && m.back==0) {
            uint a=hy_claim_irradiance(m,h.position);
            if(a!=0u) {
                link=hy_link(a,beta*hy_diffuse(m));
                if(link.x!=0) {
                    hy_deposit(a,irradiance);
                    // A strong, sharp reflector can reveal surfaces with
                    // no camera probes. Take only a subset of samples for
                    // the conditional diffuse mean. Count black samples too.
                    uint phase=hy_seed(p>>3u,0xbad809acu);
                    bool take=transmit?all((p&7u)==uint2(phase&7u,(phase>>3u)&7u)):
                        mirror && (hy_seed(p,0xa5d6e389u)&1u)==0u;
                    if(mixedReflection || (!glossy && take && media.depth==0u))address=a;
                    direct=max(0,direct-hy_diffuse(m)*irradiance);
                }
            }
        }
        // A curved receiver seen directly behind the sheet cannot use a
        // piecewise constant world-cell mean without showing cell edges.
        // An open interface does not enter the closed-medium branch. When
        // there are no receiver reuse slots, shade the rear diffuse hit locally.
        // Keep its direct-light proposal, including the visible-emitter split.
        bool rearMatte=openRefraction && HY_REUSE_SLOTS==0u && TI_RAW(0u).w!=0u &&
            through && crossed>0u && !enclosed && !knownDiffuse && !glossy && !follow &&
            media.depth==0u && m.transmit==0 && m.back==0 && any(hy_diffuse(m)>0);
#if HY_DEFER_MATTE
        bool oneRoute=true;
#if HY_SPLIT_GLASS
        oneRoute=pending==0u;
#endif
        // The terminal receiver owns the raw transmission pixel. Leave
        // side routes, resolved links and the reflected lobe in this walk.
        if(rearMatte && transmit && route==0u && oneRoute && !reuse &&
           !solidReflection && !traceEmitters && address==0u &&
           hy_defer_matte(p,h,m,v,maxCross-crossed,beta,direct,result))return 0;
#endif
        if(glossy || address!=0u || matte || rearMatte){
            uint extra=hy_seed(p,glossy?0x925c893fu:0x936a870cu);
            bool sampled;
            float3 indirect;
            uint mode=glossy?HY_GLOSSY:((matte || rearMatte)?HY_TRANSMITTED_MATTE:HY_MATTE);
            if(traceEmitters)mode=HY_VISIBLE_EMITTERS;
            if(terminal)mode=HY_SPECULAR_LIGHT;
            if(mixedReflection)mode=HY_REFLECTED_MIXED;
            float unusedT;
            float3 extraLight=hy_extend(h,m,v,extra,mode,maxCross-crossed,sampled,indirect,unusedT,p);
            // Only the diffuse part can be shared. Glossy samples stay
            // local. An unclaimed cell keeps the complete sample here.
            if(address!=0u)hy_deposit_indirect(address,indirect);
            if(address==0u || !sampled)direct+=extraLight;
        }
        result+=beta*direct;
        exact=exact && hy_delta(m) && probability==1;
        if(solidReflection) {
            mayReflectAfterSolid=false;
            reflectNext=true;
            reflected=true;
            micro=m.n;
            continue;
        }
        if(!follow)break;
        beta/=probability;
        micro=hy_micro(m,v,hy_draw(seed));
    }
    return hy_clean(result);
}
float3 hy_follow(uint2 p,TiHit h,HySurface m,float3 v,float3 micro,bool transmit,bool joint,bool sampledSheet,bool rearOwned,
                 inout uint seed,out float distance,out float source,out float2 link,out float2 receiverResponse
#if HY_DISPERSION
                 ,uint band,out bool dispersed,out float3 exactLight
#endif
                 ) {
    uint start=seed,pending=1u;
    float3 sum=0,sharp=0;
    distance=source=0;
    link=receiverResponse=0;
#if HY_DISPERSION
    dispersed=false;
    exactLight=0;
#endif
#if HY_SPLIT_GLASS
    [loop]while(pending!=0u){
        // Bit k indicates a pending walk whose lobe choices are the
        // binary digits of k. New entries always have a higher index.
        uint route=firstbitlow(pending);
        pending&=pending-1u;
#else
    {
        uint route=0u;
#endif
        uint rng=start;
        float len,kind;
        float2 record,response;
        float3 emission;
        bool splitBand=false;
        sum+=hy_follow_one(p,h,m,v,micro,transmit,joint,sampledSheet,
                          rearOwned,route,pending,emission,rng,len,kind,record,response
#if HY_DISPERSION
                          ,band,splitBand
#endif
                          );
#if HY_DISPERSION
        dispersed=dispersed || splitBand;
#endif
        sharp+=emission;
        if(route==0u){
            seed=rng;
            distance=len;
            source=kind;
            link=record;
            receiverResponse=response;
        }
    }
#if HY_DISPERSION
    if(dispersed && link.x==0)exactLight=sharp;
    else
#endif
    if(any(sharp>0)){
        float2 packed=hy_link(HY_IR_BASE,sharp);
        if(packed.x>0 && link.x==0)
            link=float2(-float(uint(packed.x)>>17u),packed.y);
        else sum+=sharp;
    }
    return hy_clean(sum);
}

void hy_shade(uint2 p,bool spec,bool glass,bool joint,bool sampledSheet) {
    float4 links=0;
    float3 r=0,t=0;
    float diffuseFraction=0;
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
    // The third random dimension selects the sparse ray in hy_prepare.
    if(spec)seed+=0x9e3779b9u;
    if(joint) {
        seed=hy_seed(p,0x8ca02747u);
        float2 u=hy_draw(seed);
        micro=hy_joint_direction(p,m,v,u);
    }
    // In Beauty, transmitted highlights would bypass specular reconstruction
    // entirely if the separate diagnostic layer were added after the filter.
    // Preserve independent optical AOVs and the unfiltered fallback.
    bool combined=spec && glass && TI_RAW(23u).z!=0u && TI_RAW(23u).y==2u && m.depth<HY_NRD_RANGE;
#if HY_SEPARATE_TRANSMISSION
    bool separate=glass && hy_rear_candidate(m);
    combined=combined && !separate;
#endif
    float transHit=0;
    uint first=spec?0u:1u,last=glass?1u:0u;
    float3 rear=0;
    bool replaced=false;
#if HY_FILTERED
    if(hy_rear_candidate(m)) {
        float4 sampleBehind=TI_LOAD(bounce_ray,p);
        if(sampleBehind.w<0) {
            last=0u;
            if(m.transmit==0) {
                // The mirror's sole lobe was already replaced. No second
                // traversal or irradiance lookup. Keep its virtual guides.
                first=1u;
                links.w=-1;
            }
#if HY_SPLIT_GLASS
            if(m.transmit>0) {
                replaced=true;
                last=1u;
            }
#endif
#if HY_SEPARATE_TRANSMISSION
            if(!separate)
#endif
                rear=sampleBehind.rgb;
        }
    }
#endif
    float probability=1;
    // D105. Closed rough interfaces keep both lobes so the specular
    // filter can use the nearer valid distance even if the other ray
    // misses. Thin rough sheets can still choose a lobe independently.
    if(combined && (m.boundary&2u)==0u && m.rough>=0.08f && asfloat(TI_RAW(20u).z)<1){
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
        float2 link,response;
#if HY_DISPERSION
        // D97. Follow the central ray first. Only split where an actual
        // interface changes the optical paths. Replay the same microfacet
        // and light variates so sampling noise stays correlated.
        uint initial=seed;
        float3 value=0,sharp=0;
        uint bands=1u;
        len=kind=0;link=response=0;
        [loop]for(uint i=0u;i<bands;i++){
            uint band=i==0u?1u:(i==1u?0u:2u);
            uint rng=initial;
            float depth,endpoint;
            float2 record,factor;
            bool dispersed;
            float3 exact;
            float3 rgb=hy_follow(p,h,m,v,micro,branch==1u,joint,sampledSheet,replaced && branch==1u,rng,
                                 depth,endpoint,record,factor,band,dispersed,exact);
            if(i==0u){
                seed=rng;len=depth;kind=endpoint;link=record;response=factor;
                if(!dispersed){value=rgb;break;}
                bands=3u;
            }
            value[band]=rgb[band];
            sharp[band]=exact[band];
        }
        if(any(sharp>0)) {
            float2 packed=hy_link(HY_IR_BASE,sharp);
            if(packed.x>0)link=float2(-float(uint(packed.x)>>17u),packed.y);
            else value+=sharp;
        }
#else
        float3 value=hy_follow(p,h,m,v,micro,branch==1u,joint,sampledSheet,replaced && branch==1u,seed,len,kind,link,response);
#endif
        if(branch==0u) {
            r=value;hit=len;source=kind;links.xy=link;
            // Opaque mirrors have no transmission record.
            if(response.x<0)links.zw=response;
        }
        else { t=value;transHit=len;links.zw=link;diffuseFraction=response.x; }
    }
    if(combined){
        // The shorter positive segment guides the combined rough-glass
        // signal (NRD 4.18, D105). A replaced receiver is in the diffuse signal.
        bool merged=(m.boundary&2u)!=0u && !replaced && m.rough>=0.08f;
        if(hit<=0 || (merged && transHit>0 && transHit<hit))hit=transHit;
        r=(r+t)/probability;
        t=0;
    }
#if HY_SEPARATE_TRANSMISSION
    if(separate)hy_transmission_out[p]=float4(t,0);
#endif
    feedback_out[p]=hy_reflected(r+rear,hit,source);
    // In the combined signal the transmission plane is otherwise unused.
#if HY_SEPARATE_TRANSMISSION
    if(separate || hy_reuse_receiver(m))TI_STORE(p,links);
#else
    if(hy_reuse_receiver(m))TI_STORE(p,links);
#endif
    // D106. The merged path writes no transmission RGB. Only that
    // path uses the spare channel for the diffuse fraction.
    else if(glass)TI_STORE(p,float4(t,combined?diffuseFraction:0));
}
#endif
#if HY_FINISH_MATTE
void hy_optics(uint2 launch) {
    uint index=hy_task_index(launch);
    if(index>=min(next_queue.Load(HY_MATTE_COUNT),HY_MATTE_CAPACITY))return;
    uint offset=HY_MATTE_BASE+index*HY_MATTE_BYTES;
    uint4 a=next_queue.Load4(offset),b=next_queue.Load4(offset+16u);
    uint4 c=next_queue.Load4(offset+32u),d=next_queue.Load4(offset+96u);
    float4 albedo=asfloat(next_queue.Load4(offset+48u));
    float4 matte=asfloat(next_queue.Load4(offset+64u));
    float4 beta=asfloat(next_queue.Load4(offset+80u));
    uint2 p=hy_coord(c.w);
    TiHit h=(TiHit)0;
    h.position=asfloat(a.xyz);h.normal=asfloat(b.xyz);h.obj=a.w;h.prim=b.w;
    HySurface m=(HySurface)0;
    m.g=h.normal;m.n=asfloat(c.xyz);m.eta=1.f;m.live=1;
    bool sampled;
    float3 indirect;
    float distance;
    float3 extra=hy_extend(h,m,0,hy_seed(p,0x936a870cu),HY_TRANSMITTED_MATTE,d.w,
                          sampled,indirect,distance,p,0,~0u,albedo.xyz,matte.xyz);
    float3 direct=asfloat(d.xyz)+extra;
    float3 partial=float3(albedo.w,matte.w,beta.w);
    partial+=beta.xyz*direct;
    TI_STORE(p,float4(hy_clean(partial),0));
}
#else
void hy_optics(uint2 launch) {
    uint index=hy_task_index(launch);
#if HY_CONTINUE
    if(index>=next_queue.Load(12u))return;
    uint item=next_queue.Load(16u+4u*hy_continuation_index(index));
#else
    if(index>=next_queue.Load(8u))return;
    uint item=next_queue.Load(16u+4u*(HY_SIZE.x*HY_SIZE.y+index));
#endif
    uint2 p=hy_coord(item&HY_PIXEL_MASK);
    // Neither spec nor glass denotes a probe that reached another interface.
    bool resume=(item&(HY_GLASS|HY_SPEC))==0u;
#if HY_REFLECT_FIRST
    // Glass primaries and resumed probes already occupy the back.
    hy_shade(p,true,false,false,false);
#else
    hy_shade(p,resume||(item&HY_SPEC)!=0u,(item&HY_GLASS)!=0u,resume,(item&HY_SAMPLED_SHEET)!=0u);
#endif
}
#endif
