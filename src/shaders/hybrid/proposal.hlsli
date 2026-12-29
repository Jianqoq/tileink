// Visible GGX normals after Heitz (S3 in docs/native/research-credits.md).
// Thin transparent layers, nested media and reflected paths share the
// same interface and visible-normal sampling code as full path tracing.
#if HY_OPTICS || HY_ENCLOSED
TiInterface hy_boundary(TiMedia media,uint obj,HySurface m) {
    bool volume=(m.boundary&2u)!=0u;
    float flags=volume?read_image(0,int2(1,uint(m.row))).w:0;
    return ti_surface_boundary(media,obj,(m.boundary&1u)!=0u,m.eta,volume,flags);
}
#endif
float3 hy_micro(HySurface m,float3 v,float2 xi) {
    if(hy_delta(m))return m.n;
    float3 t=hy_axis(m.n),b=cross(m.n,t);
    float s,c;sincos(2*HY_PI*xi.y,s,c);
    float3 h=ti_visible_normal(float3(dot(v,t),dot(v,b),max(1e-6f,dot(v,m.n))),
                               (m.rough*m.rough).xx,sqrt(xi.x)*float2(c,s));
    return hy_unit(t*h.x+b*h.y+m.n*h.z,m.n);
}

// Sample diffuse and specular lighting with a single direction. Use a
// balance mixture of cosine and visible GGX directions. Both the probe
// and a resumed optical path reconstruct it from the same pixel and seed.
float3 hy_joint_direction(uint2 p,HySurface m,float3 eye,float2 u) {
    uint coin=hy_seed(p,0xcfd58b61u);
    if(hy_joint_filtered(m) && hy_next(coin)<2.f/3.f)return reflect(-eye,hy_micro(m,eye,u.yx));
    return hy_cone(m.n,sqrt(1-u.y),u.x);
}

// Both estimators were divided by cos(theta)/pi. Multiply each by the
// ratio p_cos / p_mix, including the samples drawn from the cosine term.
// The reflection Jacobian is included in the visible normal density.
float hy_joint_weight(HySurface m,float3 v,float3 l) {
    if(!hy_joint_filtered(m))return 1;
    float nl=dot(m.n,l);
    if(nl<=0)return 0;
    float nv=max(1.e-6f,dot(m.n,v));
    float nh=saturate(dot(m.n,hy_unit(v+l,m.n)));
    float a=m.rough*m.rough,a2=a*a;
    float d=(1-nh*nh)+a2*nh*nh;
    float k=2*nl*(nv+sqrt(a2+(1-a2)*nv*nv))*d*d;
    return 3*k/(k+2*a2);
}

float hy_escape(HySurface m,float nv,float nl) {
    // Ratio of height-correlated G2 to the view-side G1 in the VNDF PDF.
    float a=m.rough*m.rough;float aa=a*a;
    float v=sqrt(aa+(1-aa)*nv*nv);
    float l=sqrt(aa+(1-aa)*nl*nl);
    return saturate(nl*(nv+v)/max(1.e-9f,nl*v+nv*l));
}

// When a visible emitter can be reached through the sampled glossy lobe,
// use that connection instead of also targeting it with a light sample.
// Delta lights still need NEE. Never drop the diffuse part of the draw.
bool hy_connect_glossy(HySurface m) {
    return m.rough*m.rough<0.08f && hy_trace_specular(m);
}

#define HY_MIXED 0u
#define HY_MATTE 1u
#define HY_GLOSSY 2u
#define HY_TRANSMITTED_MATTE 3u
#define HY_VISIBLE_EMITTERS 4u
#define HY_SPECULAR_LIGHT 5u
#define HY_REFLECTED_MIXED 6u

// A probe extends the mixed BSDF. The optics pass can request the
// conditional diffuse lighting of a hidden receiver, or a single glossy
// reflection. These paths share the material decode and traversal.
// Return unit-albedo irradiance separately, without the lobe probability,
// for probes that average only the samples that chose diffuse. Mirrors
// instead count all draws, including the zero diffuse of a specular draw.
float3 hy_extend(TiHit h,HySurface m,float3 v,uint seed,uint mode,uint layers,
                 out bool sampledDiffuse,out float3 irradiance,out float firstT,uint2 pixel=0u) {
    firstT=HY_INF;
    sampledDiffuse=false;
    irradiance=0;
    float3 throughput=1,sum=0;
    float diffuseProbability=0;
    float3 albedo=hy_diffuse(m);
    bool glossy=mode==HY_GLOSSY || mode==HY_SPECULAR_LIGHT;
    bool reflectedBase=mode==HY_REFLECTED_MIXED;
    bool connect=glossy || reflectedBase || (mode==HY_MIXED && m.transmit==0 && hy_connect_glossy(m));
    bool traceEmitters=mode==HY_VISIBLE_EMITTERS;
    uint limit=glossy?1u:(mode==HY_MATTE || traceEmitters || reflectedBase?3u:(mode==HY_TRANSMITTED_MATTE || TI_RAW(23u).w==2u?2u:1u));
    [loop]for(uint j=0u;j<limit;++j){
        float nv=saturate(dot(m.n,v));
        float3 d=hy_diffuse(m);
        float3 t=0;
        bool forceDiffuse=j==0u && (mode==HY_MATTE || mode==HY_TRANSMITTED_MATTE);
        // Only the optical walker crosses volume and open boundaries.
        bool sheet=!forceDiffuse && !glossy && layers>0u && (m.boundary&6u)==0u && m.transmit>0;
        float reflectance=0;
        if(sheet){
            float ct;
            float fr=ti_glass_fresnel(nv,1/m.eta,ct);
            reflectance=2*fr/(1+fr);
            t=m.color*((1-m.metal)*m.transmit*(1-reflectance));
        }
        float glass=sheet?m.transmit:0;
        float3 f=hy_interface(m,nv,glass,reflectance);
        float ps=glossy?1:(forceDiffuse?0:ti_luma(f));
        float pd=glossy?0:(forceDiffuse?1:ti_luma(d));
        float pt=ti_luma(t);
        float total=ps+pd+pt;
        float pick=glossy?0:hy_next(seed)*total;
        float2 xi=hy_draw(seed);
        if(traceEmitters && j==0u) {
            // Digital shift independent of the receiver and lobe choice.
            uint shift=ti_pcg((pixel.x+pixel.y*HY_SIZE.x)^settings.options.x^0x803bb11fu);
            uint x=reversebits(HY_FRAME);
            xi=float2(ti_unit(x^shift),ti_unit(ti_pascal(x)^ti_pcg(shift)));
        }
        float3 direction;
        bool transmitted=false,visibleEmitter=false;
        if(pick<pd){
            direction=hy_cone(m.n,sqrt(1-xi.y),xi.x);
            if(reflectedBase && j==0u) {
                float vh=dot(hy_unit(v+direction,m.n),direction);
                throughput*=1-saturate(hy_dielectric(m,vh)/max(1.e-6f,1-m.metal));
            }else throughput*=hy_matte_weight(m,nv);
            if(j==0u){
                sampledDiffuse=true;
                diffuseProbability=pd/total;
            }else throughput*=d*(total/pd);
        }else if(pick<pd+pt){
            direction=-v;
            throughput*=t*(total/pt);
            transmitted=true;
            visibleEmitter=true;
            layers--;
        }else if(ps>0){
            float3 micro=hy_micro(m,v,xi);
            direction=reflect(-v,micro);
            float nl=dot(direction,m.n);
            if(nl<=0)break;
            float3 F=hy_interface(m,dot(v,micro),glass,reflectance);
            throughput*=F*hy_escape(m,nv,nl)*(total/ps);
            visibleEmitter=connect;
        }else break;
        if((transmitted?-1:1)*dot(direction,m.g)<=0 || !any(throughput>0))break;
        TiHit next;
        if(!hy_closest(h.position,direction,uint2(h.obj,h.prim),m.g,next)){
            if(visibleEmitter || traceEmitters)sum+=throughput*hy_sky(direction);
            break;
        }
        if(j==0u)firstT=next.t;
        v=-direction;
        m=hy_decode(next,v,false,ti_camera_cone(h.position).x);
        if(visibleEmitter || traceEmitters)sum+=throughput*m.emission;
        // At the last vertex only read emission. The other samples share
        // this ray between the BSDF lighting estimate and continuation.
        if(mode==HY_SPECULAR_LIGHT || m.live<=0 || (traceEmitters && j+1u==limit))break;
        float3 unused;
        connect=j+1u<limit && hy_connect_glossy(m);
        sum+=throughput*hy_sample_light(m,next.position,v,uint2(next.obj,next.prim),seed,false,unused,connect,traceEmitters);
        h=next;
    }
    if(sampledDiffuse){
        // The mirror may be the only route to this surface. Include the
        // inverse selection probability exactly once, even in a one-entry
        // cell (Veach, G3 and Pharr et al., S5 in the research credits).
        irradiance=hy_clean(reflectedBase?sum/diffuseProbability:sum);
        return sum*albedo/diffuseProbability;
    }
    return sum;
}
