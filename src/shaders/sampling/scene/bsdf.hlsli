#if TI_PREFIX>=3
// Untextured raw paths can estimate the single-scatter and residual
// dielectric terms separately. Keep their marginal direction PDF for MIS.
#if TI_FULL_PATH && TI_NO_MAPS && !TI_SURFACE_ONLY && !TI_OPEN_ONLY && !TI_SIGNALS && !TI_RTXPT && \
    !TI_REUSE_GUIDES && !TI_GUIDE_SUFFIX && !TI_GUIDING && !TI_PHOTONS && !TI_VCM && !TI_SHARC && \
    !TI_POINT_PROGRAM && !defined(__spirv__)
#define TI_SAMPLE_GLASS_WEIGHT 1
#endif
#if TI_SAMPLE_GLASS_WEIGHT
static const uint ti_glass_single_part=1u;
static const uint ti_glass_residual_part=2u;
#endif
struct TiScatter {
    float3 dir;
    float pdf,spread;
    uint delta,through;
#if TI_SAMPLE_GLASS_WEIGHT
    uint glass_part;
    float glass_part_pdf;
#endif
#if TI_ROULETTE
    // Diffuse backlighting can also cross the surface. Only a sampled
    // dielectric transmission is exempt from this segment's roulette.
    bool glass_transmission;
#endif
};
float3 ti_visible_normal(float3 v,float2 alpha,float2 disk){
    float3 vh=normalize(float3(v.xy*alpha,v.z));
#if TI_ORDERED_MATH
    float d2=dot(vh.xy,vh.xy);
    float3 b=d2>1e-12f?float3(-vh.y,vh.x,0)*rsqrt(d2):float3(1,0,0);
#else
    float3 b=dot(vh.xy,vh.xy)>1e-12f?normalize(float3(-vh.y,vh.x,0)):float3(1,0,0);
#endif
    float y=lerp(sqrt(saturate(1.0f-disk.x*disk.x)),disk.y,0.5f+0.5f*vh.z);
    float z=sqrt(saturate(1.0f-disk.x*disk.x-y*y));
    float3 h=disk.x*b+y*cross(vh,b)+z*vh;
    return normalize(float3(alpha*h.xy,max(0.0f,h.z)));
}
// Visible-normal density with the reflection Jacobian already applied.
float ti_vndf_pdf(float3 v,float3 h,float2 alpha
#if TI_PREPARED_NEE_PDF
                  ,float2 view_terms=0,bool prepared=false
#endif
){
    if(any(alpha<=0.0f)||h.z<=0.0f||dot(v,h)<=0.0f)return 0;
    float3 q=float3(h.xy/alpha,h.z);
    float k=dot(q,q);
#if TI_PREPARED_NEE_PDF
    if(prepared)return 1.0f/(view_terms.x*k*k*view_terms.y);
#endif
    float3 av=float3(v.xy*alpha,v.z);
#if TI_ORDERED_MATH
    return 1.0f/(6.28318530718f*alpha.x*alpha.y*k*k*(v.z+sqrt(dot(av,av))));
#else
    return 1.0f/(6.28318530718f*alpha.x*alpha.y*k*k*(v.z+length(av)));
#endif
}
float ti_glass_fresnel(float cosine,float eta,out float transmitted){
    float s2=eta*eta*saturate(1.0f-cosine*cosine);
    transmitted=sqrt(saturate(1.0f-s2));
    if(eta==1.0f)return 0.0f;
    if(s2>=1.0f)return 1.0f;
    float2 a=float2(eta*cosine,cosine),b=float2(transmitted,eta*transmitted);
    float2 f=(a-b)/(a+b);
    return saturate(0.5f*dot(f,f));
}
#if !TI_OPTICAL_INTERFACE_ONLY
// Airy interference for unpolarized dielectric film. Three wavelength
// samples control proposal selection only, never the eventual spectral BSDF.
float ti_film(float cosine,float ratio,float film,float nm){
    float sin2=saturate(1-cosine*cosine);
    float cf=sqrt(saturate(1-sin2/(film*film)));
    float cs=sqrt(saturate(1-sin2*ratio*ratio));
    if(cs==0)return 1;
    float2 ab=float2(cosine,film*cosine),ba=float2(film*cf,cf);
    float2 bc=float2(film*cf,cf/ratio),cb=float2(cs/ratio,film*cs);
    float2 a=(ab-ba)/max(1e-8f,ab+ba),b=(bc-cb)/max(1e-8f,bc+cb);
    float3 phase=cos(12.56637061f*nm*film*cf/float3(610,550,460));
    float3 x=2*a.x*b.x*phase,y=2*a.y*b.y*phase;
    float3 rs=(a.x*a.x+b.x*b.x+x)/max(1e-7f,1+a.x*a.x*b.x*b.x+x);
    float3 rp=(a.y*a.y+b.y*b.y+y)/max(1e-7f,1+a.y*a.y*b.y*b.y+y);
    return saturate(dot((rs+rp)*0.5f,float3(0.2126f,0.7152f,0.0722f)));
}
#if TI_INTEGRATE && !TI_SURFACE_ONLY
#if !TI_GLASS_PROFILE
float4 ti_glass_plane(uint k,float2 f){
    return lerp(lerp(asfloat(TI_RAW(k)),asfloat(TI_RAW(k+1u)),f.x),
                lerp(asfloat(TI_RAW(k+13u)),asfloat(TI_RAW(k+14u)),f.x),f.y);
}
#endif
float4 ti_glass_loss(float mu,float alpha,float eta){
#if TI_GLASS_PROFILE
    float x=saturate(mu)*12;
    uint i=min(uint(x),11u);
    uint k=TI_RAW(12).w+i+(eta>1?13u:0u);
    float4 v=lerp(asfloat(TI_RAW(k)),asfloat(TI_RAW(k+1u)),x-i);
#else
    float3 p=saturate(float3(mu,sqrt(alpha),0.5f*abs(log2(eta))))*12;
    uint3 i=min(uint3(p),11u);
    uint k=TI_RAW(12).w+i.x+13u*i.y+169u*i.z;
    float3 f=p-float3(i);
    float4 v=lerp(ti_glass_plane(k,f.xy),ti_glass_plane(k+169u,f.xy),f.z);
#endif
    return eta>1?v.yxwz:v;
}
#endif
struct TiLobes {
    float2 tail;
    float residual;
    float diffuse,back,base,coat,glass,sheen;
    float2 alpha;
    float coat_alpha,eta,exponent;
    float3 n,t,b,coat_n;
    float4 film;
    uint thin;
};
float3 ti_axis(float3 n){
// When |n.z| is near one the cross product has a nonzero Z component.
// Only the filtered compute baseline rounds the last addition separately.
// RAW needs the full three-component dot in ti_rg_unit.
#if TI_ORDERED_MATH && TI_SIGNALS
    float3 w=cross(abs(n.z)<0.999f?float3(0,0,1):float3(1,0,0),n);
    precise float d=dot(w.xy,w.xy)+w.z*w.z;
    return w*rsqrt(d);
#else
    return normalize(cross(abs(n.z)<0.999f?float3(0,0,1):float3(1,0,0),n));
#endif
}
float3 ti_local(TiLobes l,float3 v){
    return float3(dot(v,l.t),dot(v,l.b),dot(v,l.n));
}
// The filtered SPIR-V compute path rounds the incident cosine in YXZ
// order. RAW uses the XYZ order of ti_rg_dot. Match the corresponding
// producer in each stage, including grazing directions.
#if defined(__spirv__) && (TI_GUIDE_SUFFIX || (TI_ORDERED_MATH && TI_SIGNALS))
float ti_view_cosine(float3 v,float3 n){
    precise float xy=mad(v.y,n.y,v.x*n.x);
    precise float z=xy+v.z*n.z;
    return z;
}
float3 ti_local_view(TiLobes l,float3 v){
    return float3(dot(v,l.t),dot(v,l.b),ti_view_cosine(v,l.n));
}
#else
#define ti_view_cosine(v,n) dot(n,v)
#define ti_local_view ti_local
#endif
float ti_alpha(float r){return r>0?max(0.001f,r*r):0;}
float ti_interface_f(TiLobes l,float cosine){
    float z;
    float f=ti_glass_fresnel(cosine,l.eta,z);
#if !TI_COMPACT_PATH_MATERIALS
    if(l.film.x>0 && z>0)f=lerp(f,ti_film(cosine,l.eta,l.film.y,l.film.w),l.film.x);
#endif
    return l.thin!=0u?2*f/(1+f):f;
}
float3 ti_shading_normal(float3 n,float3 g,float3 view){
    return dot(n,view)>0 && dot(n,g)>0?normalize(n):g;
}
TiLobes ti_material_lobes(float4 m[16],float3 g,float3 view,TiInterface boundary){
    TiLobes l=(TiLobes)0;
    l.n=ti_shading_normal(m[12].xyz,g,view);
#if TI_COMPACT_PATH_MATERIALS
    l.t=ti_axis(l.n);
#else
    l.coat_n=ti_shading_normal(m[13].xyz,g,view);
    float3 axis=m[15].xyz-l.n*dot(l.n,m[15].xyz);
    axis=dot(axis,axis)>1e-10f?normalize(axis):ti_axis(l.n);
    float s,c;
    sincos(m[8].y,s,c);
    // Isotropic proposals must not rotate their random stream at UV seams.
    l.t=m[8].x>0?normalize(axis*c+cross(l.n,axis)*(m[15].w*s)):ti_axis(l.n);
#endif
    l.b=cross(l.n,l.t);
    l.eta=boundary.from_ior/boundary.to_ior;
    l.thin=uint(boundary.op==0u);
    float alpha=ti_alpha(saturate(m[1].y));
#if TI_COMPACT_PATH_MATERIALS
    l.alpha=alpha.xx;
#else
    l.alpha=float2(alpha>0?lerp(alpha,1,saturate(m[8].x*m[8].x)):0,alpha);
    l.coat_alpha=ti_alpha(saturate(m[5].y));
    l.film=m[7];
    l.film.y/=boundary.from_ior;
    l.film.w*=boundary.from_ior;
#endif
    float metal=saturate(m[1].x);
    float f=ti_interface_f(l,saturate(ti_view_cosine(view,l.n)));
#if !TI_STANDARD && !TI_SIMPLE_LOBES
    // Strict floating point cannot fold a zero material factor multiplied
    // by a runtime Fresnel term. Leave absent lobes zero-initialized.
    float z;
    l.coat=saturate(m[5].x)*ti_glass_fresnel(saturate(dot(l.coat_n,view)),1.0f/1.5f,z);
    l.sheen=(1-l.coat)*saturate(max(m[6].x,max(m[6].y,m[6].z)))*0.5f;
    l.exponent=rcp(max(0.01f,m[6].w*m[6].w));
#endif
    float body=1-l.coat-l.sheen;
#if !TI_ROUGH_BASE
    // Rough base palettes exclude specular transmission. Keep the
    // zero-initialized weight explicit even under strict FP rules.
    l.glass=body*(1-metal)*saturate(m[8].z);
#endif
    float spec=saturate(m[4].a*max(m[4].r,max(m[4].g,m[4].b)));
    float share=clamp(f*spec,0.02f,0.98f);
#if TI_DISTANT_PATH && TI_ROUGH_BASE && TI_STANDARD
    // Estimate the remaining diffuse flux from the decoded base color.
    // Only the proposal changes. Sampling and MIS both use these weights.
    float diffuseY=ti_luma(saturate(m[0].rgb));
    share=clamp(share/(share+(1-share)*diffuseY),0.02f,0.98f);
#endif
    float opaque=body*(1-metal)*(1-saturate(m[8].z));
    l.base=body*metal+opaque*share;
    float scattering=max(0.0f,body-l.glass-l.base);
#if !TI_STANDARD || TI_BASE_MAP_ONLY || TI_LINEAR_MAPS || TI_POINT_LOOKUP
    l.back=scattering*saturate(m[10].w);
#endif
    l.diffuse=scattering-l.back;
    // Select the broad lobe by missing flux, including the radiance
    // conversion across the interface. Replay and light walks use the
    // same analytic proposal without requiring the integration LUT.
    l.tail=0;
    if(l.glass>0 && l.thin==0u && l.eta!=1 && alpha>0){
        float a=sqrt(l.alpha.x*l.alpha.y);
#if TI_INTEGRATE && !TI_SURFACE_ONLY
        float4 loss=ti_glass_loss(saturate(dot(view,l.n)),a,l.eta);
        float eta2=l.eta*l.eta;
        // Shared by NEE and continuation, including guided paths.
        l.residual=loss.x/max(1e-8f,loss.z+loss.w/eta2);
#endif
#if TI_INTEGRATE && !TI_SURFACE_ONLY
        float p=loss.z*eta2/max(1e-12f,loss.z*eta2+loss.w);
        l.tail=float2(l.glass*min(0.9f,loss.x),clamp(p,0.05f,0.95f));
#else
        l.tail=float2(l.glass*min(0.5f,a*(l.eta>1?1.12f:0.61f)),0.5f);
#endif
    }
    return l;
}
// Density with respect to solid angle. Atoms are evaluated separately.
float ti_single_pdf(TiLobes l,float3 view,float3 dir,float3 g
#if TI_PREPARED_NEE_PDF
                    ,float3 local_view=0,float2 view_terms=0,bool prepared=false
#endif
){
#if TI_PREPARED_NEE_PDF
    float3 v=prepared?local_view:ti_local_view(l,view),d=ti_local(l,dir);
#else
    float3 v=ti_local_view(l,view),d=ti_local(l,dir);
#endif
    if(v.z<=0 || dot(dir,g)==0)return 0;
    float result=0;
    if(dot(dir,g)>0){
        if(d.z>0){
            float3 h=normalize(v+d);
#if TI_ATLAS_DIELECTRIC
            float glass=0;
            [branch]if(l.glass>0 && l.eta!=1)glass=l.glass*ti_interface_f(l,l.thin!=0u?v.z:dot(v,h));
#else
            float glass=l.eta==1?0:l.glass*ti_interface_f(l,l.thin!=0u?v.z:dot(v,h));
#endif
            result=l.diffuse*d.z*0.31830988618f+(l.base+glass)*ti_vndf_pdf(v,h,l.alpha
#if TI_PREPARED_NEE_PDF
                ,view_terms,prepared
#endif
            );
            if(l.sheen>0){
                // Charlie projected NDF, then the half-vector Jacobian.
                float sinTheta=length(h.xy);
                result+=l.sheen*(2+l.exponent)*pow(sinTheta,l.exponent)*h.z/(25.13274123f*dot(v,h));
            }
        }
        if(l.coat>0 && dot(dir,l.coat_n)>0){
            float3 t=ti_axis(l.coat_n),b=cross(l.coat_n,t),h=normalize(dir+view);
            result+=l.coat*ti_vndf_pdf(float3(dot(view,t),dot(view,b),dot(view,l.coat_n)),
                float3(dot(h,t),dot(h,b),dot(h,l.coat_n)),l.coat_alpha.xx);
        }
    }else if(d.z<0){
        result=l.back*(-d.z)*0.31830988618f;
        if(l.glass>0 && l.eta!=1 && l.alpha.y>0 && l.thin==0u){
            float3 h=normalize(v*l.eta+d);
            if(h.z<0)h=-h;
            float a=dot(v,h),b=dot(d,h);
            float den=l.eta*a+b;
            if(a>0 && b<0 && den!=0){
                float jac=abs(b)/(den*den);
                result+=l.glass*(1-ti_interface_f(l,a))*ti_vndf_pdf(v,h,l.alpha
#if TI_PREPARED_NEE_PDF
                    ,view_terms,prepared
#endif
                )*4*a*jac;
            }
        }
    }
    return result;
}
// Broad support is needed on *both* sides of a rough solid, including
// directions below the critical angle where the single event has zero PDF.
float ti_broad_pdf(float reflected_share,float z,float geometry_cosine,float view_cosine){
    return geometry_cosine*z>0 && view_cosine>0 ? abs(z)*0.31830988618f*(z>0?reflected_share:1-reflected_share):0;
}
#if TI_PREPARED_NEE_PDF
// The five scores share the receiver's local view and GGX masking term.
// Keep the same solid-angle mixture and floating-point product order.
struct TiNeePdfView {
    float3 local_view;
    float2 terms;
};
TiNeePdfView ti_prepare_nee_pdf(TiLobes l,float3 view){
    TiNeePdfView pdf;
    pdf.local_view=ti_local_view(l,view);
    float3 scaled=float3(pdf.local_view.xy*l.alpha,pdf.local_view.z);
    pdf.terms=float2(6.28318530718f*l.alpha.x*l.alpha.y,pdf.local_view.z+length(scaled));
    return pdf;
}
float ti_nee_pdf(TiLobes l,float3 view,float3 dir,float3 g,TiNeePdfView pdf){
    float broad=ti_broad_pdf(l.tail.y,dot(l.n,dir),dot(dir,g),pdf.local_view.z);
    return lerp(ti_single_pdf(l,view,dir,g,pdf.local_view,pdf.terms,true),broad,l.tail.x);
}
#endif
#if TI_SAMPLE_GLASS_WEIGHT
float ti_bsdf_pdf_parts(TiLobes l,float3 view,float3 dir,float3 g,
                        out float single,out float broad){
#else
float ti_bsdf_pdf(TiLobes l,float3 view,float3 dir,float3 g){
#endif
    float p=l.tail.x,z=dot(l.n,dir);
    float both=ti_broad_pdf(l.tail.y,z,dot(dir,g),ti_view_cosine(view,l.n));
#if TI_SAMPLE_GLASS_WEIGHT
    single=ti_single_pdf(l,view,dir,g);
    broad=both;
    return lerp(single,both,p);
}
float ti_bsdf_pdf(TiLobes l,float3 view,float3 dir,float3 g){
    float single,broad;
    return ti_bsdf_pdf_parts(l,view,dir,g,single,broad);
#else
    return lerp(ti_single_pdf(l,view,dir,g),both,p);
#endif
}
#endif
#endif
