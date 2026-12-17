// Directional scattering response times the incident cosine, expressed in
// the same measure as ti_bsdf_pdf or ti_atom. Keep proposal biases (e.g.
// the specular safety floor) out of the physical layer weights.
float ti_smith_exit(float3 d,float2 alpha){
    float z=abs(d.z);
    return 2*z/max(1e-12f,z+length(float3(d.xy*alpha,z)));
}
float ti_reflection_kernel(float3 v,float3 d,float2 alpha,bool atom){
    if(v.z<=0||d.z<=0)return 0;
    if(atom)return alpha.y==0 && dot(reflect(-v,float3(0,0,1)),d)>0.999999f?1:0;
    return ti_vndf_pdf(v,normalize(v+d),alpha)*ti_smith_exit(d,alpha);
}
float3 ti_response(float4 m[16],TiLobes l,float3 g,float3 view,float3 dir,bool atom){
    float3 v=ti_local(l,view),d=ti_local(l,dir);
    float3 base=saturate(m[0].rgb);
    float metal=saturate(m[1].x),trans=saturate(m[8].z);
    float3 spec=saturate(m[4].rgb*m[4].w);
    float z;
    float3 spec_share=spec*ti_glass_fresnel(saturate(v.z),l.eta,z);
    float3 sheen=saturate(m[6].rgb);
    float body=max(0.0f,1-l.coat-l.sheen);
    float3 opaque=body*(1-metal)*(1-trans);
    float3 diffuse=opaque*(1-spec_share)*base;
    float back=saturate(m[10].w);
    float3 response=0;
    if(dot(g,dir)>0){
        if(l.coat>0){
            float3 n=l.coat_n,t=ti_axis(n),b=cross(n,t);
            response+=l.coat*ti_reflection_kernel(float3(dot(t,view),dot(b,view),dot(n,view)),
                float3(dot(t,dir),dot(b,dir),dot(n,dir)),l.coat_alpha.xx,atom);
        }
        if(d.z<=0)return response;
        float3 h=normalize(v+d);
        float vh=saturate(dot(v,h));
        float f=l.eta==1?0:ti_interface_f(l,l.thin!=0u?v.z:vh);
        float3 metal_rgb=lerp(base,1.0f,pow(1-vh,5.0f));
        float3 mirror=body*metal*metal_rgb+opaque*spec_share+l.glass*f;
        response+=mirror*ti_reflection_kernel(v,d,l.alpha,atom);
        if(!atom){
            response+=diffuse*(1-back)*d.z*0.31830988618f;
            if(l.sheen>0){
                float k=(2+l.exponent)*pow(length(h.xy),l.exponent)*h.z/(25.13274123f*max(1e-8f,vh));
                response+=sheen*(0.5f*(1-l.coat)*k);
            }
        }
    }else if(d.z<0){
        if(!atom)response+=diffuse*back*saturate(m[10].rgb)*(-d.z)*0.31830988618f;
        if(l.glass>0){
            float eta2=l.thin!=0u?1:l.eta*l.eta;
            // The visible-normal sampler includes the Fresnel split and
            // refraction Jacobian. Radiance additionally changes by eta^2.
            if(atom){
                float f=l.eta==1?0:ti_interface_f(l,v.z);
                response+=l.glass*(1-f)*eta2*base;
            }else if(l.thin==0u && l.eta!=1 && l.alpha.y>0){
                TiLobes glass=l;
                glass.back=0;
                response+=base*(eta2*ti_bsdf_pdf(glass,view,dir,g)*ti_smith_exit(d,l.alpha));
            }
        }
    }
    return response;
}
