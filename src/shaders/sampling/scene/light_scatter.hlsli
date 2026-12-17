#if TI_PREFIX>=3
// Isotropic GGX visible normals (Heitz). Sample the projected visible
// disk in stretched view space, then undo the stretch. Reflection uses
// the 1/(4 |v.h|) Jacobian. Below-surface draws are null, never retried.
struct TiScatter {float3 dir; float pdf; uint delta;};
float3 ti_visible_normal(float3 v,float alpha,float2 disk){
    float3 vh=normalize(float3(v.xy*alpha,v.z));
    float3 b=dot(vh.xy,vh.xy)>1e-12f?normalize(float3(-vh.y,vh.x,0)):float3(1,0,0);
    float y=lerp(sqrt(saturate(1.0f-disk.x*disk.x)),disk.y,0.5f+0.5f*vh.z);
    float z=sqrt(saturate(1.0f-disk.x*disk.x-y*y));
    float3 h=disk.x*b+y*cross(vh,b)+z*vh;
    return normalize(float3(alpha*h.xy,max(0.0f,h.z)));
}
float ti_vndf_pdf(float3 v,float3 h,float alpha){
    if(alpha==0.0f)return 0.0f;
    float a2=alpha*alpha;
    float q=dot(h.xy,h.xy)+a2*h.z*h.z;
    float d=a2/(3.14159265359f*q*q);
    return d/(2.0f*(v.z+sqrt(v.z*v.z+a2*dot(v.xy,v.xy))));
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
struct TiLobes {
    float diffuse, base, coat, mirror, glass;
    float alpha, coat_alpha, eta;
};
TiLobes ti_lobes(uint2 p,uint bounce,inout float3 n){
    float4 mr=asfloat(TI_RAW(4u));
    uint4 flags=TI_RAW(5u);
    uint kind=flags.x;
    float transmission=asfloat(flags.y);
    float eta=asfloat(flags.z);
#if TI_PREFIX==4
    uint2 size=settings.region.xy;
    uint2 valid=TI_ATLAS==2?size:uint2(2u,3u)*size;
    if(bounce==1u && TI_LOAD(surface_inputs,p+valid).w>0.0f){
        kind=4u;
        mr=float4(saturate(TI_LOAD(surface_inputs,p+uint2(size.x,0)).xy),0,0);
        transmission=0.0f;eta=1.0f/1.5f;
#if TI_ATLAS==4
        mr.zw=saturate(TI_LOAD(surface_inputs,p+size).xy);
        transmission=saturate(TI_LOAD(surface_inputs,p+uint2(0,2u*size.y)).z);
        eta=rcp(clamp(TI_LOAD(surface_inputs,p+uint2(3u*size.x,0)).z,1.0f,100.0f));
#endif
        float3 shading=TI_LOAD(surface_inputs,p+uint2(0,TI_ATLAS==2?size.y:3u*size.y)).xyz;
        if(dot(n,shading)>0.0f)n=normalize(shading);
    }
#endif
    TiLobes l=(TiLobes)0;
    l.eta=eta;
    l.alpha=mr.y>0.0f?max(0.001f,mr.y*mr.y):0.0f;
    l.coat_alpha=mr.w>0.0f?max(0.001f,mr.w*mr.w):0.0f;
    if(kind==0u)l.diffuse=1.0f;
    else if(kind==1u)l.base=1.0f;
    else if(kind==2u)l.mirror=1.0f;
    else if(kind==3u)l.glass=1.0f;
    else{
        // Proposal probabilities only. Never evaluate integrated radiance.
        l.coat=0.25f*mr.z;
        float opaque=(1.0f-l.coat)*(1.0f-mr.x);
        l.glass=opaque*transmission;
        l.diffuse=(opaque-l.glass)*0.8f;
        l.base=max(0.0f,1.0f-l.coat-l.glass-l.diffuse);
    }
    if(l.alpha==0.0f){l.mirror+=l.base;l.base=0;}
    if(l.coat_alpha==0.0f){l.mirror+=l.coat;l.coat=0;}
    return l;
}
TiScatter ti_scatter(uint2 p,uint bounce,float3 normal,float3 view,float2 u,uint key){
    TiScatter x=(TiScatter)0;
    float3 n=normal;
    TiLobes l=ti_lobes(p,bounce,n);
    if(dot(n,view)<=0.0f)n=normal;
    float3 t=normalize(cross(abs(n.z)<0.999f?float3(0,0,1):float3(1,0,0),n));
    float3 b=cross(n,t);
    float3 v=float3(dot(t,view),dot(b,view),saturate(dot(view,n)));
    float s,c;
    sincos(6.28318530718f*u.y,s,c);
    float2 disk=sqrt(u.x)*float2(c,s);
    float choose=ti_unit(ti_pcg(key^0x438926fbu));
    float3 d;
    if(choose<l.diffuse+l.base+l.coat){
        if(choose<l.diffuse)d=float3(disk,sqrt(saturate(1.0f-u.x)));
        else d=reflect(-v,ti_visible_normal(v,choose<l.diffuse+l.base?l.alpha:l.coat_alpha,disk));
        if(d.z<=0.0f)return x;
        float3 h=normalize(d+v);
        // All continuous techniques that can produce this direction.
        x.pdf=l.diffuse*d.z*0.31830988618f+
              l.base*ti_vndf_pdf(v,h,l.alpha)+l.coat*ti_vndf_pdf(v,h,l.coat_alpha);
    }else{
        // Mirror, smooth coat and Fresnel reflection are the same atom.
        // Never add a solid-angle density to this discrete probability.
        float z;
        float f=ti_glass_fresnel(v.z,l.eta,z);
        float transmit=l.glass*(1.0f-f);
        bool through=choose>=1.0f-transmit;
        d=through?float3(-l.eta*v.xy,-z):float3(-v.xy,v.z);
        x.pdf=through?transmit:l.mirror+l.glass*f;
        x.delta=1u;
    }
    x.dir=normalize(d.x*t+d.y*b+d.z*n);
    return x;
}
#endif
