#if TI_PREFIX>=3
// Integrate all lobes which place mass on the selected atom. In particular,
// a smooth clearcoat with a different normal has a distinct mirror atom.
float ti_atom(TiLobes l,float3 view,bool coat,bool through){
    bool smooth=l.alpha.y==0;
    float f=l.eta==1?0:ti_interface_f(l,ti_local_view(l,view).z);
    float mass=1-l.tail.x;
    if(through)return mass*l.glass*(1-f);
    bool aligned=all(l.coat_n==l.n);
    float base=smooth?l.base+l.glass*f:0;
    float top=l.coat_alpha==0?l.coat:0;
    return mass*(aligned?base+top:(coat?top:base));
}
#if TI_STRATIFY_GLASS && !TI_ROUGH_BASE
// For a single smooth solid lobe the Fresnel decision also gives its PDF.
// Keep the sampled direction and both hemisphere tests of ti_sample_lobe.
TiScatter ti_sample_smooth_solid(TiLobes l,float3 g,float3 view,float choice){
    TiScatter x=(TiScatter)0;
    float3 v=ti_local_view(l,view),h=float3(0,0,1);
    if(v.z<=0)return x;
    float f=l.eta==1?0:ti_interface_f(l,v.z);
    x.through=uint(choice>=f);
    float3 d;
    if(x.through!=0u){
        d=l.eta==1?-v:refract(-v,h,l.eta);
        x.pdf=1-f;
#if TI_ROULETTE
        x.glass_transmission=true;
#endif
    }else{
#if TI_ORDERED_MATH
        d=mad(2.0f*ti_rg_incidence(v,h),h,-v);
#else
        d=reflect(-v,h);
#endif
        x.pdf=f;
    }
    float side=x.through!=0u?-1:1;
    if(d.z*side<=0 || !(x.pdf>0 && isfinite(x.pdf)))return (TiScatter)0;
    x.dir=normalize(l.t*d.x+l.b*d.y+l.n*d.z);
    if(dot(x.dir,g)*side<=0)return (TiScatter)0;
    x.delta=1u;
    return x;
}
#endif
// rough_only is a compile-time choice in the Local camera integrator.
// It excludes only tail, coat, glass, sheen and mirror events. The back
// diffuse lobe keeps the same interval and the same hemisphere tests.
TiScatter ti_sample_lobe(TiLobes l,float3 g,float3 view,float2 u,float2 choices,bool rough_only,
                         float reflectionProposal,out float weight){
    weight=1;
    TiScatter x=(TiScatter)0;
    float3 v=ti_local_view(l,view);
    if(v.z<=0)return x;
    float s,c;
    sincos(6.28318530718f*u.y,s,c);
    float2 disk=sqrt(u.x)*float2(c,s);
    float tail=l.tail.x;
    if(!rough_only && choices.x<tail){
        x.through=uint(choices.y>=l.tail.y);
#if TI_ROULETTE
        x.glass_transmission=x.through!=0u;
#endif
        x.dir=normalize(l.t*disk.x+l.b*disk.y+l.n*((x.through!=0u?-1:1)*sqrt(saturate(1-u.x))));
        if(dot(x.dir,g)*(x.through==0u?1:-1)<=0)return (TiScatter)0;
        x.spread=1;
#if TI_SAMPLE_GLASS_WEIGHT
        float single,broad;
        x.pdf=ti_bsdf_pdf_parts(l,view,x.dir,g,single,broad);
        if(reflectionProposal==0){
            x.glass_part=ti_glass_residual_part;
            x.glass_part_pdf=tail*broad;
        }
#else
        x.pdf=ti_bsdf_pdf(l,view,x.dir,g);
#endif
        return x;
    }
    float choice=rough_only?choices.x:(choices.x-tail)/(1-tail);
    bool top=!rough_only && choice<l.coat;
    bool glass=!rough_only && !top && choice<l.coat+l.glass;
    if(top){
        float3 n=l.coat_n,t=ti_axis(n),b=cross(n,t);
        float3 vc=float3(dot(view,t),dot(view,b),dot(view,n));
        float3 h=float3(0,0,1);
        if(l.coat_alpha>0)h=ti_visible_normal(vc,l.coat_alpha.xx,disk);
        else x.delta=1u;
        x.dir=reflect(-view,t*h.x+b*h.y+n*h.z);
        x.spread=l.coat_alpha;
        if(dot(x.dir,n)<=0)return (TiScatter)0;
    }else{
        float3 d;
        float threshold=rough_only?0:l.coat+l.glass;
        bool diffuse=!glass && choice<threshold+l.diffuse+l.back;
        if(diffuse){
            x.through=uint(choice>=threshold+l.diffuse);
            d=float3(disk,(x.through==0u?1:-1)*sqrt(saturate(1-u.x)));
            x.spread=1;
        }else{
            bool sheen=!rough_only && !glass && choice<threshold+l.diffuse+l.back+l.sheen;
            float3 h=float3(0,0,1);
            if(sheen){
                float q=pow(u.x,1.0f/(2+l.exponent));
                h=float3(q*float2(c,s),sqrt(saturate(1-q*q)));
                if(dot(v,h)<=0)return x;
                x.spread=1;
            }else if(rough_only || l.alpha.y>0){
                h=ti_visible_normal(v,l.alpha,disk);
                x.spread=max(l.alpha.x,l.alpha.y);
            }else x.delta=1u;
#if TI_ORDERED_MATH
            d=mad(2.0f*ti_rg_incidence(v,h),h,-v);
#else
            d=reflect(-v,h);
#endif
            if(glass){
                float f=l.eta==1?0:ti_interface_f(l,l.thin!=0u?v.z:dot(v,h));
#if TI_STRATIFY_GLASS
                // Reweight only the chosen microfacet event. Keep x.pdf at
                // the physical BSDF density used by both sides of light MIS.
                // Total reflection and a matched interface stay deterministic.
                // A grazing sheet can be mostly reflective. In that case
                // stratify the true Fresnel CDF instead of starving it.
                if(reflectionProposal>0 && f>0 && f<1 && !(reflectionProposal==0.25f && f>0.5f)){
                    weight=choices.y<reflectionProposal?f/reflectionProposal:(1-f)/(1-reflectionProposal);
                    f=reflectionProposal;
                }
#endif
                if(choices.y>=f){
                    x.through=1u;
#if TI_ROULETTE
                    x.glass_transmission=true;
#endif
                    if(l.thin!=0u||l.eta==1){
                        d=-v;
                        x.delta=1u;
                        x.spread=0;
                    }else d=refract(-v,h,l.eta);
                }
            }
        }
        if((x.through==0u?d.z:-d.z)<=0)return (TiScatter)0;
        x.dir=normalize(l.t*d.x+l.b*d.y+l.n*d.z);
    }
    // Shading normals cannot turn reflection into transmission.
    if(dot(x.dir,g)*(x.through==0u?1:-1)<=0)return (TiScatter)0;
#if TI_SAMPLE_GLASS_WEIGHT
    if(x.delta==0 && glass && reflectionProposal==0){
        float single,broad;
        x.pdf=ti_bsdf_pdf_parts(l,view,x.dir,g,single,broad);
        x.glass_part=ti_glass_single_part;
        x.glass_part_pdf=(1-tail)*single;
    }else
#endif
    x.pdf=x.delta!=0u?ti_atom(l,view,top,x.through!=0u):ti_bsdf_pdf(l,view,x.dir,g);
    if(!(x.pdf>0 && isfinite(x.pdf)))return (TiScatter)0;
    return x;
}
TiScatter ti_sample_bsdf(TiLobes l,float3 g,float3 view,float2 u,float2 choices,bool rough_only=false){
    float unused;
    return ti_sample_lobe(l,g,view,u,choices,rough_only,0,unused);
}
#if TI_PREFIX==4
TiFootprint ti_scattered_frame(TiFootprint f,float3 view,TiLobes l,float3 dn[2],TiScatter x,TiHit hit){
    bool through=x.through!=0u;
    bool coat=!through && dot(reflect(-view,l.coat_n),x.dir)>dot(reflect(-view,l.n),x.dir);
    return ti_propagate(f,view,coat?l.coat_n:l.n,dn,x.dir,l.thin!=0u?1:l.eta,through,x.delta!=0u,hit);
}
#endif
#ifdef TI_PATH_WAVE
// Reverse the geometric side and the boundary, not just the incident ray.
// Useful for reciprocity checks and a future bidirectional consumer.
float ti_reverse(float4 m[16],TiInterface t,float3 g,float3 view,TiScatter pick){
    if(pick.pdf<=0)return 0;
    if(pick.through!=0u){
        g=-g;
        m[12].xyz=-m[12].xyz;
        m[13].xyz=-m[13].xyz;
        m[15].w=-m[15].w;
        if(t.op!=0u){
            float prev=t.from_ior;
            t.from_ior=t.to_ior;
            t.to_ior=prev;
        }
    }
    TiLobes r=ti_material_lobes(m,g,pick.dir,t);
    if(pick.delta==0u)return ti_bsdf_pdf(r,pick.dir,view,g);
    bool coat=dot(reflect(-pick.dir,r.coat_n),view)>dot(reflect(-pick.dir,r.n),view);
    return ti_atom(r,pick.dir,coat,pick.through!=0u);
}
#endif
#if TI_PREFIX==3
TiLobes ti_uniform_lobes(float3 n){
    float4 mr=asfloat(TI_RAW(4u));
    uint4 flags=TI_RAW(5u);
    uint kind=flags.x;
    TiLobes l=(TiLobes)0;
    l.n=n;l.coat_n=n;l.t=ti_axis(n);l.b=cross(n,l.t);
    l.eta=asfloat(flags.z);
    l.alpha=ti_alpha(mr.y);
    l.coat_alpha=ti_alpha(mr.w);
    if(kind==0u)l.diffuse=1;
    else if(kind==1u || kind==2u)l.base=1;
    else if(kind==3u)l.glass=1;
    else{
        l.coat=0.25f*mr.z;
        float opaque=(1-l.coat)*(1-mr.x);
        l.glass=opaque*asfloat(flags.y);
        l.diffuse=(opaque-l.glass)*0.8f;
        l.base=max(0.0f,1-l.coat-l.glass-l.diffuse);
    }
    return l;
}
#endif
#endif
