// Directional scattering response times the incident cosine, expressed in
// the same measure as ti_bsdf_pdf or ti_atom. Keep proposal biases (e.g.
// the specular safety floor) out of the physical layer weights.
float ti_smith_exit(float3 d,float2 alpha){
    float z=abs(d.z);
#if TI_ORDERED_MATH
    float3 v=float3(d.xy*alpha,z);
    return 2*z/max(1e-12f,z+sqrt(dot(v,v)));
#else
    return 2*z/max(1e-12f,z+length(float3(d.xy*alpha,z)));
#endif
}
float ti_reflection_kernel(float3 v,float3 d,float2 alpha,bool atom){
    if(v.z<=0||d.z<=0)return 0;
    if(atom)return alpha.y==0 && dot(reflect(-v,float3(0,0,1)),d)>0.999999f?1:0;
    return ti_vndf_pdf(v,normalize(v+d),alpha)*ti_smith_exit(d,alpha);
}
float3 ti_albedo(float mu,float alpha,uint profile=0){
#if TI_ALBEDO_PROFILE
    float x=saturate(mu)*32;
    uint i=min(uint(x),31u);
    uint k=profile+i;
    return lerp(asfloat(TI_RAW(k).xyz),asfloat(TI_RAW(k+1u).xyz),x-i);
#else
    float2 xy=saturate(float2(mu,sqrt(alpha)))*32;
    uint2 ij=min(uint2(xy),31u);
    float2 f=xy-ij;
    uint k=TI_RAW(1).y+ij.x+33u*ij.y;
#if TI_ORDERED_MATH
    return ti_rg_lerp(ti_rg_lerp(asfloat(TI_RAW(k).xyz),asfloat(TI_RAW(k+1u).xyz),f.x),
                ti_rg_lerp(asfloat(TI_RAW(k+33u).xyz),asfloat(TI_RAW(k+34u).xyz),f.x),f.y);
#else
    return lerp(lerp(asfloat(TI_RAW(k).xyz),asfloat(TI_RAW(k+1u).xyz),f.x),
                lerp(asfloat(TI_RAW(k+33u).xyz),asfloat(TI_RAW(k+34u).xyz),f.x),f.y);
#endif
#endif
}
// Kulla-Conty missing-energy lobe, cosine included. The product of
// directional losses makes the correction reciprocal. No highlight clamp.
// Both base lobes share the directional albedo, including its LUT taps.
float ti_multiple_energy(float3 e,float mu,float alpha,uint profile=0){
    if(alpha<=0||e.z>=0.99999f)return 0;
    float loss=(1-e.x)*(1-ti_albedo(mu,alpha,profile).x)/(1-e.z);
    return 0.31830988618f*mu*loss*e.z;
}
float3 ti_multiple(float energy,float average,float3 favg){
    return energy*favg*favg/max(1e-6f,1-favg*(1-average));
}
#if !TI_SURFACE_ONLY
// Reciprocal two-sided residual. Divide transmitted radiance by eta^2
// when normalizing flux. Thin sheets and delta interfaces have no tail.
float ti_glass_multiple(TiLobes l,float d,float alpha){
    float2 b=ti_glass_loss(abs(d),alpha,l.eta).xy;
    return l.residual*(d<0?b.y:b.x)*abs(d)*0.31830988618f;
}
#endif
#if TI_SAMPLE_GLASS_WEIGHT
// Walter et al. (2007) and Heitz (2018): the BTDF and its VNDF proposal
// share the unmasked Fresnel and direction Jacobian. The residual is a
// separate positive term and uses its own conditional proposal.
float3 ti_sampled_glass_weight(float4 m[16],TiLobes l,TiScatter scatter){
    if(scatter.glass_part_pdf<=0)return 0;
    float3 d=ti_local(l,scatter.dir);
    float3 base=saturate(m[0].rgb);
    bool relative=(uint(m[1].w)&TI_GLASS_BSDF)!=0u;
    if(scatter.glass_part==ti_glass_single_part){
        float3 tint=d.z<0 ? base*(relative?1:l.eta*l.eta) : 1;
        return tint*(ti_smith_exit(d,l.alpha)/(1-l.tail.x));
    }
    float3 tint=d.z<0?base:1;
    if(d.z<0 && relative)tint/=l.eta*l.eta;
    return ti_glass_multiple(l,d.z,sqrt(l.alpha.x*l.alpha.y))*tint/scatter.glass_part_pdf;
}
#endif
float3 ti_response(float4 m[16],TiLobes l,float3 g,float3 view,float3 dir,bool atom,out float3 matte){
    matte=0;
    float3 v=ti_local_view(l,view),d=ti_local(l,dir);
    float3 base=saturate(m[0].rgb);
    float metal=saturate(m[1].x),trans=saturate(m[8].z);
    float3 spec=saturate(m[4].rgb*m[4].w);
    float z;
    float alpha=sqrt(l.alpha.x*l.alpha.y);
#if TI_ALBEDO_PROFILE
    uint profile=asuint(m[11].x);
#else
    const uint profile=0;
#endif
    // Pure transmission has no opaque directional albedo to integrate.
    float3 e=0;
    [branch]if(trans<1 || metal>0)e=ti_albedo(v.z,alpha,profile);
    float f0=ti_glass_fresnel(1,l.eta,z);
    float3 avg=l.eta==1?0:spec*(f0+(1-f0)/21);
    // Scale the integrated dielectric Fresnel between F0 and grazing for
    // nonstandard IOR. An index-matched surface has no interface.
    float fd=l.eta==1?0:lerp(f0*e.x,e.x,saturate((e.y-0.04f*e.x)/max(1e-6f,0.96f*e.x)));
    float3 spec_share=saturate(spec*fd+(1-e.x)*avg*avg*e.z/max(1e-6f,1-avg*(1-e.z)));
    float3 sheen=saturate(m[6].rgb);
    float body=max(0.0f,1-l.coat-l.sheen);
    float3 opaque=body*(1-metal)*(1-trans);
    float3 diffuse=opaque*(1-spec_share)*base;
    float back=saturate(m[10].w);
    float3 response=0;
    if(dot(g,dir)>0){
#if !TI_ALBEDO_PROFILE
        if(l.coat>0){
            float3 n=l.coat_n,t=ti_axis(n),b=cross(n,t);
            response+=l.coat*ti_reflection_kernel(float3(dot(t,view),dot(b,view),dot(n,view)),
                float3(dot(t,dir),dot(b,dir),dot(n,dir)),l.coat_alpha.xx,atom);
            if(!atom && dot(n,dir)>0){
                float3 coat_e=ti_albedo(dot(n,view),l.coat_alpha);
                response+=l.coat*ti_multiple(ti_multiple_energy(coat_e,dot(n,dir),l.coat_alpha),coat_e.z,1);
            }
        }
#endif
        if(d.z<=0)return response;
        float3 h=normalize(v+d);
        float vh=saturate(dot(v,h));
        float f=l.eta==1?0:ti_interface_f(l,l.thin!=0u?v.z:vh);
        float3 metal_rgb=lerp(base,1.0f,pow(1-vh,5.0f));
        float3 mirror=body*metal*metal_rgb+opaque*spec*ti_glass_fresnel(vh,l.eta,z)+l.glass*f;
        response+=mirror*ti_reflection_kernel(v,d,l.alpha,atom);
        if(!atom){
            float energy=ti_multiple_energy(e,d.z,alpha,profile);
            response+=body*metal*ti_multiple(energy,e.z,base+(1-base)/21);
            response+=opaque*ti_multiple(energy,e.z,avg);
            matte=diffuse*(1-back)*d.z*0.31830988618f;
            response+=matte;
            if(l.sheen>0){
                float k=(2+l.exponent)*pow(length(h.xy),l.exponent)*h.z/(25.13274123f*max(1e-8f,vh));
                response+=sheen*(0.5f*(1-l.coat)*k);
            }
        }
    }else if(d.z<0){
        if(!atom){
            matte=diffuse*back*saturate(m[10].rgb)*(-d.z)*0.31830988618f;
            response+=matte;
        }
        if(l.glass>0){
            float eta2=l.thin!=0u || (uint(m[1].w)&TI_GLASS_BSDF)!=0u?1:l.eta*l.eta;
            // The visible-normal sampler includes the Fresnel split and
            // refraction Jacobian. Absolute radiance also changes by eta^2.
            // The relative Glass closure reports BSDF/PDF without that
            // conversion, including on the rough residual below (D91).
            if(atom){
                float f=l.eta==1?0:ti_interface_f(l,v.z);
                response+=l.glass*(1-f)*eta2*base;
            }else if(l.thin==0u && l.eta!=1 && l.alpha.y>0){
                TiLobes glass=l;
                glass.back=0;
                response+=base*(eta2*ti_single_pdf(glass,view,dir,g)*ti_smith_exit(d,l.alpha));
            }
        }
    }
#if !TI_SURFACE_ONLY
    if(!atom && l.residual>0 && dot(g,dir)*d.z>0)
    {
        float3 tint=d.z<0?base:1;
        if(d.z<0 && (uint(m[1].w)&TI_GLASS_BSDF)!=0u)tint/=l.eta*l.eta;
        response+=l.glass*ti_glass_multiple(l,d.z,alpha)*tint;
    }
#endif
    return response;
}
