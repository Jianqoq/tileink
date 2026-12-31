// Independent RTXPT-style RR guide producer. Only the first camera sample
// owns guides. A first-segment environment miss can also supply the exact
// reflected term of a smooth sheet to the lighting pass.
// Reference: NVIDIA-RTX/RTXPT 303b408, DenoisingGuidesBaker and
// PathTracerDenoisingLayersHandleHit. Material evaluation stays in Tileink.
#if TI_RTXPT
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
    if(motion_object==~0u)return hit.position;
#if TI_ORDERED_MATH
    return ti_rg_position(ti_old_model(motion_object),x);
#else
    return mul(ti_old_model(motion_object),float4(x,1));
#endif
}
struct TiRtxptPlane {
    float3 normal, diffuse, specular;
    float roughness;
    float3 stable, motion;
    float travel, weight;
    uint branch;
    bool blocked,sky,directSky;
#if TI_SCATTERING_GUIDES
    float3 scattering;
#endif
};
struct TiRtxptLobes {
    float3 diffuse, specular, reflection, transmission;
};
float ti_rtxpt_mean(float3 c){
    return (c.r+c.g+c.b)/3.f;
}
float3 ti_rtxpt_delta(TiHit h){
    if(TI_RAW(12).x==0u || !ti_needs_pose(h))return 0;
    return ti_prior_point(h,true)-h.position;
}
float2 ti_rtxpt_project(uint2 p,float4 q,float2 fallback){
    if(TI_RAW(12).x==0u)return fallback;
    float w=dot(q,asfloat(TI_RAW(16)));
    if(!(w>0))return fallback;
    float2 prev=float2(dot(q,asfloat(TI_RAW(13))),dot(q,asfloat(TI_RAW(14))))/w;
    return (prev*float2(0.5f,-0.5f)+0.5f)*settings.region.xy-(float2(p)+0.5f);
}
float ti_rtxpt_depth(float3 pos){
    float4 q=float4(pos,1);
    float w=dot(q,asfloat(TI_RAW(11)));
    return w>0?saturate(dot(q,asfloat(TI_RAW(24)))/w):0;
}
// Correlated Smith GGX fit (Ray Tracing Gems, ch. 32, eq. 4). Keep the
// directional integral used for RR distinct from delta branch throughput.
float3 ti_rtxpt_integral(float3 f0,float a,float c){
    float c2=c*c,c3=c2*c,a3=a*a*a;
    float bias=(0.995367f-1.38839f*c+a*(1.97442f*c-0.24751f))/
        (1+2.68132f*c+52.366f*c3+a*(16.0932f-3.98452f*c+59.3013f*c3)
            +a3*(-5.18731f+255.259f*c+2544.07f*c3));
    float scale=(3.82901f*c-0.0564526f+a*(16.91f-11.0303f*c))/
        (1+4.11118f*c2-1.37886f*c3+a*(19.3254f-28.9947f*c2+16.9514f*c3)
            +a3*(0.545386f+96.0994f*c2-79.4492f*c3));
    return f0*max(0,scale)+max(0,bias)*saturate(50*ti_rtxpt_mean(f0));
}
TiRtxptLobes ti_rtxpt_bsdf(float4 m[16],TiLobes l,float3 view){
    float nv=saturate(ti_view_cosine(view,l.n));
    float metal=saturate(m[1].x);
    float3 color=saturate(m[0].rgb);
    float f=ti_interface_f(l,nv);
    float st=(1-metal)*saturate(m[8].z);
    float dt=(1-metal)*saturate(m[10].w);
    float r=(1-l.eta)/(1+l.eta);
    float3 f0=lerp(r*r*saturate(m[4].rgb*m[4].w),color,metal);
    float rough=saturate(m[1].y);
    TiRtxptLobes b;
    b.diffuse=(1-st)*lerp(color*(1-metal),color,dt);
    b.specular=ti_rtxpt_integral((1-st)*f0,rough<0.04f?0:rough*rough,nv)+st*color;
    b.reflection=st*f+(1-st)*lerp(f0,1.f,pow(1-nv,5.f));
    b.transmission=color*st*(1-f);
    return b;
}
// Transform receiver normals and displacements back to the camera branch.
// A reflection changes handedness. A refraction uses the shortest rotation.
float3x3 ti_rtxpt_basis(float3 n,float3 outgoing,float3 incoming,bool through){
    float3x3 identity=float3x3(1,0,0,0,1,0,0,0,1);
    if(!through)return identity-2*float3x3(n.x*n,n.y*n,n.z*n);
    float3 v=cross(outgoing,incoming);
    float3x3 k=float3x3(0,-v.z,v.y,v.z,0,-v.x,-v.y,v.x,0);
    return identity+k+mul(k,k)/max(1e-6f,1+dot(outgoing,incoming));
}
// The branch word is read from the low end. Each pair identifies an
// interface, followed by a 1 sentinel at the chosen denoising surface.
// Eleven interfaces and the sentinel fit exactly in a float on queue cuts.
static const uint ti_rr_surface=1u, ti_rr_mirror=2u, ti_rr_through=3u;
static const uint ti_rr_tracking=1u<<23;
static const float ti_rr_sky_sheet=3.f;
uint ti_rr_dominant(uint flags,TiLobes l){
    uint mode=(flags>>5u)&3u;
    if(mode!=0u)return mode;
    if(l.glass>0)return ti_rr_through;
    return l.diffuse+l.back+l.sheen<=1e-5f?ti_rr_mirror:ti_rr_surface;
}
bool ti_rr_block(uint flags,float3 dn[2],uint2 p,uint vertex){
    uint mode=(flags>>7u)&3u;
    if(mode==0u || mode==3u)return mode==3u;
    // dn already spans a projected pixel on the tangent plane, including
    // the increase in footprint at grazing angles. Don't apply it twice.
    float curve=max(dot(dn[0],dn[0]),dot(dn[1],dn[1]));
    float u=ti_unit(ti_pcg(ti_pcg(p.x^settings.region.w)^ti_pcg(p.y^vertex)));
    float threshold=(mode==1u?0.03f:0.0005f)*(0.3f+0.9f*u);
    return curve>threshold*threshold;
}
bool ti_rr_split(uint flags,float rough){
    return (flags&512u)==0u && rough<0.04f;
}
// A unique delta reflection carries the primary layer with it. Dominance
// selects between split paths and must not veto this unambiguous case.
// Do not replace a solid interface, a mixed BSDF or a separate coat.
bool ti_rr_can_replace(TiLobes l,bool blocked){
    return !blocked && l.glass==0 && l.base>0 &&
        l.diffuse+l.back+l.sheen+l.coat<=1e-5f;
}

// Compare the two virtual receivers at the same jittered camera sample.
// Only a planar delta interface can promote the reflected receiver to
// primary. For a narrow glossy lobe use its centre for specular motion
// only. The transmitted image still owns the main depth and motion.
bool ti_rr_parallax(uint2 p,float3 pos,float3 view,TiRtxptPlane reflected,
                    TiRtxptPlane transmitted,bool glossy,out float2 reflection,out bool preferReflection,
                    out float separation){
    reflection=0;
    preferReflection=false;
    separation=0;
    float4 r=float4(pos-view*reflected.travel+reflected.motion,1);
    float4 t=float4(pos-view*transmitted.travel+transmitted.motion,1);
    float4 clipW=asfloat(TI_RAW(16));
    if(!(dot(r,clipW)>0 && dot(t,clipW)>0))return false;
    reflection=ti_rtxpt_project(p,r,0);
    float2 delta=reflection-ti_rtxpt_project(p,t,0);
    float slip=dot(delta,delta);
    if(!isfinite(slip))return false;
    if(glossy)return true;
    // The main guides already contain the deterministic radiance along
    // this prefix. Do not switch layers on the strength of an emitter.
    float a=reflected.weight*ti_rtxpt_mean(reflected.diffuse+reflected.specular);
    if(ti_rtxpt_mean(reflected.stable)>a)return false;
    float b=transmitted.weight*ti_rtxpt_mean(transmitted.diffuse+transmitted.specular)
        +ti_rtxpt_mean(transmitted.stable);
    // During a dolly the two flows converge near the focus of expansion,
    // even for widely separated receivers. Keep both guides and the same
    // depth choice through subpixel motion and stops. Only displacements
    // wider than a pixel increase the reflected contour's importance.
    float distancePx=sqrt(slip);
    preferReflection=a*max(1.f,distancePx)>0.5f*b;
#if TI_STRATIFY_GLASS && !TI_SPARSE_LIGHTING
    // As the two receivers separate by a pixel, their contours can no
    // longer share the same reconstruction footprint. At 1 spp favour
    // the receiver whose depth and motion drive reconstruction.
    if(preferReflection && settings.features.z==1u)
        separation=saturate(2*distancePx-1);
#endif
    return true;
}

TiRtxptPlane ti_rtxpt_follow(TiHit start,TiLobes first,float3 incoming,
                            TiMedia media,TiInterface boundary,bool through,float3 throughput,
                            uint2 pixel,bool primary){
    TiRtxptPlane result=(TiRtxptPlane)0;
    float3 n=first.n;
    float eta=first.eta,spread=max(first.alpha.x,first.alpha.y);
    float3x3 basis=float3x3(1,0,0,0,1,0,0,0,1);
    float2 cone=ti_camera_cone(start.position);
    float travel=0;
    uint path=0;
    [loop]for(uint step=0;step<min(11u,settings.features.y);step++){
        if(!all(isfinite(throughput)) || !any(throughput>0))break;
        path|=(through?ti_rr_through:ti_rr_mirror)<<(2u*step);
        bool solid=boundary.op!=0u;
        float ratio=through && solid?eta:1;
        float3 dir=through?(ratio==1?incoming:refract(incoming,n,ratio)):reflect(incoming,n);
        if(!((through?-1:1)*dot(dir,start.normal)>0))break;
        float3 from=ti_scatter_origin(start,through,solid,-incoming,step!=0u && media.depth>0u);
        if(through && !ti_cross(media,boundary,start.obj))break;
        uint enclosing=~0u;
#if !TI_SURFACE_ONLY && !TI_OPEN_ONLY
        if(media.depth>0u)enclosing=media.ids[ti_media_top(media.depth)];
#endif
        TiHit h;
        if(!ti_trace_from(from,dir,0,3.402823466e38f,255u,uint2(start.obj,start.prim),enclosing,h)){
            if(media.depth==0u){
                result.stable+=throughput*ti_environment(dir);
                result.weight=saturate(ti_rtxpt_mean(throughput));
                result.sky=true;
                result.directSky=step==0u;
            }
            break;
        }
        travel+=h.t;
        if(!isfinite(travel))break;
        TiVolume medium=ti_volume(media);
        float3 transmittance=ti_beer(medium,h.t,true);
#if TI_SCATTERING_GUIDES
        // For a straight ray in an index-matched medium, the probability
        // of reaching the surface and that of scattering are distinct.
        // Accumulate the latter in the guide walk, independent of the
        // stochastic lighting path. PBRT (D82), Hofmann et al. (D101).
        if(through && ratio==1 && medium.rate>0){
            float3 scatterFraction=medium.rate/(medium.rate+medium.absorption);
            result.scattering+=throughput*(1-transmittance)*scatterFraction*medium.albedo;
        }
#endif
        throughput*=transmittance;
        if(!all(isfinite(throughput)) || !any(throughput>0))break;
        cone=ti_advance_cone(cone,h.t,spread,ratio);
#if !TI_RESOLVE_AT_MATERIAL
        ti_resolve_geometry(h,dir,true);
#endif
        float4 m[16],uv;
        float3 dn[2],departure;
        TiFootprint footprint=(TiFootprint)0;
        if(!ti_path_material(h,-dir,cone.x,footprint,dn,m,uv,departure,true))break;
        basis=mul(basis,ti_rtxpt_basis(n,dir,incoming,through));
        uint flags=uint(m[1].w);
        bool unlit=(flags&2u)!=0u;
        result.stable+=throughput*(m[2].rgb*m[2].w+(unlit?m[0].rgb:0));
        boundary=ti_surface_boundary(media,h.obj,m[14].z>0,max(1.f,m[3].z),m[8].w>0,m[1].w);
        TiLobes l=ti_material_lobes(m,h.normal,-dir,boundary);
        TiRtxptLobes bsdf=ti_rtxpt_bsdf(m,l,-dir);
        bool block=ti_rr_block(flags,dn,pixel,step+2u);
        if(block && !result.blocked){
            result.blocked=true;
            result.motion=mul(basis,ti_rtxpt_delta(h));
            result.travel=travel;
        }
        uint choice=ti_rr_dominant(flags,l);
        bool transmit=ti_rtxpt_mean(bsdf.transmission)>0.001f;
        bool reflectable=ti_rtxpt_mean(bsdf.reflection)>0.001f;
        // Only reuse this layer when no non-delta component needs it.
        // A material's branch choice remains stable across Fresnel changes.
        bool reuse=primary ? (reflectable && !transmit && ti_rr_can_replace(l,block)) :
            (choice!=ti_rr_surface && (transmit || reflectable) && l.diffuse+l.back+l.sheen<=1e-5f);
        if(!unlit && step+1u<min(11u,settings.features.y) && ti_rr_split(flags,m[1].y) && reuse){
            through=transmit && (choice==ti_rr_through || !reflectable);
            throughput*=through?bsdf.transmission:bsdf.reflection;
            eta=l.eta;
            spread=max(l.alpha.x,l.alpha.y);
            n=l.n;
            start=h;
            incoming=dir;
            continue;
        }
        result.branch=path|(1u<<(2u*(step+1u)));
        result.normal=mul(basis,l.n);
        if(!result.blocked){
            result.motion=mul(basis,ti_rtxpt_delta(h));
            result.travel=travel;
        }
        result.diffuse=unlit?0:bsdf.diffuse;
        result.specular=unlit?0:bsdf.specular;
        result.roughness=saturate(m[1].y)*(block?0.2375f:1);
        result.weight=saturate(ti_rtxpt_mean(throughput));
        break;
    }
    return result;
}

// RR consumes FP16 albedos. Pack them once to leave room for the primary
// layer's previous world position, without a second full-resolution atlas.
float ti_rr_pack(float2 v){
    uint2 h=f32tof16(clamp(v,0.f,65504.f));
    return asfloat(h.x|(h.y<<16u));
}
void ti_rtxpt_guides(uint2 p,TiHit hit,float3 view,float4 m[16],TiLobes l,
                     TiMedia media,TiInterface boundary,float3 dn[2],float3 emission,out uint branch){
    uint2 row=uint2(0,settings.region.y);
    uint flags=uint(m[1].w);
    TiRtxptLobes bsdf=ti_rtxpt_bsdf(m,l,view);
    float rough=saturate(m[1].y);
    float3 stable=max(0,m[2].rgb*m[2].w);
    bool block=ti_rr_block(flags,dn,p,1u);
    bool primary=ti_rr_can_replace(l,block);
    bool planar=max(dot(dn[0],dn[0]),dot(dn[1],dn[1]))<=1e-12f;
    float3 displacement=ti_rtxpt_delta(hit);
    bool fixedPlane=planar && !block && !any(displacement!=0);
    // Only widen the first interface. A rough closed dielectric does not
    // have the straight transmission of a sheet. Preserve artist vetoes.
    bool glossy=rough>=0.04f && rough<0.125f && fixedPlane && l.glass==1 &&
        l.thin!=0u && l.eta!=1 && (flags&512u)==0u && ti_rr_dominant(flags,l)==ti_rr_through;
    TiRtxptPlane reflected=(TiRtxptPlane)0;
    TiRtxptPlane transmitted=(TiRtxptPlane)0;
    [branch]if(ti_rr_split(flags,rough) || glossy){
        [loop]for(uint i=0;i<2u;i++){
            bool through=i==1u;
            float3 energy=through?bsdf.transmission:bsdf.reflection;
            if(ti_rtxpt_mean(energy)<=0.001f)continue;
            TiRtxptPlane layer=ti_rtxpt_follow(hit,l,-view,media,boundary,through,energy,p,primary);
            if(through)transmitted=layer;
            else reflected=layer;
        }
    }
    [branch]if(glossy){
        // Project the angular GGX half-width at the reflected receiver.
        // Beyond a local footprint a centre ray no longer describes the
        // lobe. Never promote a missing receiver or a sky hit to a plane.
        float2 cone=ti_camera_cone(hit.position);
        float t=reflected.travel;
        float width=2*max(l.alpha.x,l.alpha.y)*t/max(cone.x+cone.y*t,1e-7f);
        if(!(width<=16 && reflected.weight>0 && transmitted.weight>0) ||
            reflected.sky || transmitted.sky || reflected.blocked || transmitted.blocked){
            reflected=(TiRtxptPlane)0;
            transmitted=(TiRtxptPlane)0;
            glossy=false;
        }else{
            // Suppress only the emitter proxy in the albedo guide. The
            // sampled HDR radiance and the transmitted layer are untouched.
            reflected.stable*=rsqrt(1+width*width);
        }
    }
    float3 pos=hit.position;
    float3 previous=pos+displacement;
    float2 flow=ti_rtxpt_project(p,float4(previous,1),0);
    float depth=ti_rtxpt_depth(pos);
    float3 normal=l.n;
    float3 diffuse=bsdf.diffuse;
    float3 specular=bsdf.specular;
    bool mirror=reflected.weight>0;
    bool behind=transmitted.weight>0;
    uint choice=ti_rr_dominant(flags,l);
    bool replace=mirror && !behind && primary;
    // The primary emitter stays on the real surface. Its radiance must
    // not tint the albedo of the receiver behind the virtual camera.
    stable=(replace?0:stable)+(reflected.stable+transmitted.stable);
    bool takeT=behind && choice==ti_rr_through;
    bool takeR=replace || (mirror && (choice==ti_rr_mirror || (choice==ti_rr_through && !behind)));
    bool dual=false;
    float2 reflectionFlow=0;
    float separation=0;
    // A moving interface also changes the virtual camera. The receiver
    // motion alone is sufficient only for a stationary planar interface.
    [branch]if(takeT && mirror && (rough==0 || glossy) && fixedPlane && TI_RAW(12).x!=0u &&
        !reflected.sky && !transmitted.sky && !reflected.blocked && !transmitted.blocked){
        bool preferReflection;
        dual=ti_rr_parallax(p,pos,view,reflected,transmitted,glossy,reflectionFlow,preferReflection,separation);
        if(preferReflection){
            takeT=false;
            takeR=true;
        }
    }
    branch=ti_rr_surface;
    if(takeT || takeR){
        TiRtxptPlane layer=reflected;
        if(takeT)layer=transmitted;
        branch=layer.branch;
        if(!block){
            pos-=view*layer.travel;
            if(layer.sky && !layer.blocked){
                flow=ti_rtxpt_project(p,float4(-view,0),0);
                depth=0;
            }else{
                flow=dual && takeR?reflectionFlow:ti_rtxpt_project(p,float4(pos+layer.motion,1),flow);
                depth=ti_rtxpt_depth(pos);
            }
        }
        if(replace)previous=pos+layer.motion;
        block=block||layer.blocked;
    }
    if(block)branch=0u;
    if(replace){
        normal=reflected.normal;
        rough=reflected.roughness;
        diffuse=reflected.diffuse;
        specular=reflected.specular;
    }else if(behind || mirror){
        float3 w=float3(saturate(1-reflected.weight-transmitted.weight),reflected.weight,transmitted.weight);
        w=(0.2f*w+0.01f)*float3(1,float(mirror),float(behind));
        w+=0.05f*float3(float(!takeT&&!takeR),float(takeR),float(takeT));
        w/=w.x+w.y+w.z;
        float3 geometry=w;
#if TI_STRATIFY_GLASS
        // A dim receiver with high transmission can otherwise hide the
        // reflected contour. Keep color weights independent to avoid
        // counting receiver albedo twice. Neither estimate enters HDR.
        if(behind && mirror && l.glass==1){
            float r=reflected.weight*ti_rtxpt_mean(reflected.diffuse+reflected.specular)+ti_rtxpt_mean(reflected.stable);
            float t=transmitted.weight*ti_rtxpt_mean(transmitted.diffuse+transmitted.specular)+ti_rtxpt_mean(transmitted.stable);
            geometry=float3(w.x,r,t)/(w.x+r+t);
            geometry=lerp(geometry,float3(0,1,0),separation);
        }
#endif
        normal=geometry.x*normal+geometry.y*reflected.normal+geometry.z*transmitted.normal;
        rough=geometry.x*rough+geometry.y*reflected.roughness+geometry.z*transmitted.roughness;
        diffuse=w.x*diffuse+w.y*reflected.diffuse+w.z*transmitted.diffuse;
        specular=w.x*specular+w.y*reflected.specular+w.z*transmitted.specular;
    }
#if TI_SCATTERING_GUIDES
    // The transport signal is still combined. Weight the surface cues by
    // the surviving surface reflectance relative to the volume's albedo.
    // Isotropic scattering has no material normal or specular lobe.
    float scatterShare=ti_rtxpt_mean(transmitted.scattering);
    if(scatterShare>0 && behind && !mirror && !block && l.eta==1){
        float surface=transmitted.weight*ti_rtxpt_mean(transmitted.diffuse+transmitted.specular)
            +ti_rtxpt_mean(transmitted.stable);
        float weight=scatterShare/(scatterShare+surface);
        normal=lerp(normal,view,weight);
        diffuse=lerp(diffuse,transmitted.scattering,weight);
        specular*=1-weight;
        rough=lerp(rough,1,weight);
    }
#endif
    if(block)rough*=0.2375f;
    if(rough>=0.25f)branch=0u;
    float tag=1;
#if TI_STRATIFY_GLASS && !TI_SPARSE_LIGHTING
    // A delta reflection directly into the environment has no remaining
    // random choices. The guide ray already evaluated F * Le. Exclude
    // media, analytic panels and mixed lobes the guide does not integrate.
    // Only reuse the position slot when specular tracking is inactive.
    if(takeT && fixedPlane && reflected.directSky && !transmitted.sky &&
       !transmitted.blocked && rough>=0.25f && m[1].y==0 && l.alpha.y==0 &&
       l.glass==1 && l.thin!=0u && l.tail.x==0 && media.depth==0u &&
       boundary.op==0u && settings.features.z==1u && TI_RAW(0).x!=0u && TI_RAW(3).z==0u){
        tag=ti_rr_sky_sheet;
        previous=reflected.stable;
        // Keep illumination out of the transmitted material's albedo.
        // The full scene-linear signal still goes through a single RR.
        diffuse=transmitted.diffuse;
        specular=transmitted.specular;
        stable=max(0,stable-reflected.stable);
    }
#endif
    float3 reference=sqrt(stable/(1+max(stable.r,max(stable.g,stable.b))));
    float mean=ti_rtxpt_mean(reference);
    diffuse=lerp(diffuse,lerp(reference,0.5f,0.2f),mean/(ti_rtxpt_mean(diffuse)+sqrt(mean)+1e-7f));
    normal=dot(normal,normal)>1e-10f?normalize(normal):float3(0,0,1);
    // Pack three half values alongside the half roughness. The receiver
    // sign bit distinguishes PSR (including black ink gaps) from sky (0)
    // and positive surface tags. Read packed words as bits.
    if(dual){
        // Tag 2 replaces the stochastic distance tracker with a complete
        // reflected motion vector. Its spare component carries the
        // current sample's separation to the first lighting vertex.
        tag=2;
        previous=float3(reflectionFlow,separation);
        branch=0u;
    }
    if(replace){
        float3 e=emission/float(max(settings.features.z,1u));
        rough=ti_rr_pack(float2(rough,e.x));
        tag=asfloat(asuint(ti_rr_pack(e.yz))|0x80000000u);
    }
    secondary_out[p]=float4(normal,rough);
    secondary_out[p+row]=float4(ti_rr_pack(diffuse.xy),ti_rr_pack(float2(diffuse.z,specular.x)),ti_rr_pack(specular.yz),depth);
    secondary_out[p+2*row]=float4(previous,tag);
    secondary_out[p+3*row]=float4(flow,0,0);
}

// In a multi-sample film the first path owns motion, but each camera
// sample owns only its share of the surface emission.
void ti_rr_add_emission(uint2 p,float3 emission){
    if(!any(emission>0))return;
    uint2 q=p+uint2(0,2*settings.region.y);
    float4 receiver=secondary_out[q];
    uint gb=asuint(receiver.w);
    if((gb&0x80000000u)==0)return;
    float4 nr=secondary_out[p];
    uint r=asuint(nr.w);
    float3 sum=f16tof32(uint3(r>>16u,gb&65535u,(gb>>16u)&32767u))
        +emission/float(settings.features.z);
    nr.w=asfloat((r&65535u)|(f32tof16(min(sum.x,65504.f))<<16u));
    receiver.w=asfloat(asuint(ti_rr_pack(sum.yz))|0x80000000u);
    secondary_out[p]=nr;
    secondary_out[q]=receiver;
}

// The main sampled path owns specular distance. The queue and the guide
// baker share two otherwise unused channels, with no extra GPU allocation.
// z > 0 denotes an unfinished branch. z == 0 publishes the final distance.
void ti_rr_set_track(uint2 p,uint branch,float travel){
    uint2 address=p+uint2(0,3*settings.region.y);
    float2 motion=secondary_out[address].xy;
    secondary_out[address]=float4(motion,float(branch),travel);
}
void ti_rr_suspend(uint2 p,TiSignals g){
    if(g.rr_branch!=0u)ti_rr_set_track(p,g.rr_branch,g.rr_t);
}
void ti_rr_resume(uint2 p,inout TiSignals g){
    float2 data=secondary_out[p+uint2(0,3*settings.region.y)].zw;
    g.rr_branch=uint(data.x);
    g.rr_t=data.y;
}
void ti_rr_receiver(uint2 p,float distance,bool stop,inout TiSignals g){
    g.rr_t+=distance;
    ++g.rr_branch;
    if(!stop && g.rr_branch<=ti_rr_tracking+4u)return;
    g.rr_branch=0u;
    if(g.rr_t>0.001f && isfinite(g.rr_t))ti_rr_set_track(p,0u,g.rr_t);
}
void ti_rr_scatter(TiScatter x,float rough,inout TiSignals g){
    uint id=g.rr_branch;
    if(id==0u || id>=ti_rr_tracking)return;
    if(id==ti_rr_surface){
        // Roughness is perceptual, while the scatter cone stores GGX alpha.
        // The diffuse, sheen and volume samplers mark their spread as 1.
        g.rr_branch=x.pdf>0 && x.spread<=0.35f*0.35f?ti_rr_tracking:0u;
    }else{
        uint next=x.through!=0u?ti_rr_through:ti_rr_mirror;
        bool onBranch=(x.delta!=0u || (rough<0.04f && x.spread<0.04f*0.04f));
        g.rr_branch=onBranch && (id&3u)==next?id>>2u:0u;
    }
}
#endif
