#if TI_GUIDING
// Stratify lookups across resolutions instead of paying for both on
// every miss. The address is independent of the scatter variates, so
// each path uses its conditional mixture for both MIS evaluations.
float4 ti_world_guide(TiHit hit,TiLobes l,bool fine,out float4 second){
    float4 best=0;
    second=0;
    uint width=settings.region.x;
    uint height=(settings.region.y+1u)/2u;
    uint n=width*height;
    float4 expected=ti_world_tag(hit.position,hit.obj,fine);
    uint base=ti_world_base(expected,n);
    [unroll]for(uint i=0;i<4u;i++){
        uint id=base+i;
        if(id>=n)continue;
        uint2 q=uint2(id%width,id/width);
        float4 tag=fine?TI_LOAD(fine_table,q):TI_LOAD(world_table,q);
        if(any(tag!=expected))continue;
        q.y+=height;
        float4 a=fine?TI_LOAD(fine_table,q):TI_LOAD(world_table,q);
        float r=length(a.xyz);
        if(r>second.w && r>0.78f*a.w && dot(a.xyz,l.n)>0){
            float4 candidate=float4(a.xyz/r,r);
            if(r>best.w){second=best;best=candidate;}
            else second=candidate;
        }
    }
    float scale=0.14f*l.diffuse/(1+best.w+second.w);
    second.w*=scale;
    best.w*=scale;
    return best;
}
#endif
#if TI_GUIDING || TI_PHOTONS
// Negative weights encode narrow photon proposals. The continuous
// density is the marginal over *both* lobes and the defensive BSDF.
float ti_lobe_pdf(float4 guide,float3 d){
    float c=saturate(dot(guide.xyz,d));
    float c2=c*c,c4=c2*c2;
    float density=1.432394488f*c4*c4;
#if TI_PHOTONS
    if(guide.w<0)density=20.53098766f*pow(c,128.0f);
#endif
    return density*abs(guide.w);
}
float ti_guided_pdf(float4 a,float4 b,float3 d,float pdf){
    return (1-abs(a.w)-abs(b.w))*pdf+ti_lobe_pdf(a,d)+ti_lobe_pdf(b,d);
}
TiScatter ti_guided_sample(float4 a,float4 b,TiLobes l,float3 g,float3 view,float2 u,float2 choices){
    TiScatter x=(TiScatter)0;
    float probability=abs(a.w)+abs(b.w);
    if(choices.x<probability){
        float4 guide=choices.x<abs(a.w)?a:b;
        float z=pow(u.x,guide.w<0?1.0f/129:1.0f/9),s,c;
        sincos(6.28318530718f*u.y,s,c);
        float3 t=ti_axis(guide.xyz);
        x.dir=z*guide.xyz+sqrt(saturate(1-z*z))*(t*c+cross(guide.xyz,t)*s);
        // A clearcoat can scatter below the base shading normal.
        if(dot(x.dir,g)<=0)return (TiScatter)0;
        x.pdf=ti_bsdf_pdf(l,view,x.dir,g);
        x.spread=1;
    }else{
        choices.x=(choices.x-probability)/(1-probability);
        x=ti_sample_bsdf(l,g,view,u,choices);
        if(x.pdf<=0)return x;
    }
    x.pdf=x.delta!=0u?x.pdf*(1-probability):ti_guided_pdf(a,b,x.dir,x.pdf);
    return x;
}
#endif

// A finite emitter behind glass has zero straight shadow visibility. Use
// the early proposal to guide the existing continuous scatter instead.
// Never add its energy here. The sampled path still traces every interface.
#if TI_NEE_FEEDBACK
struct TiAtGuide {
    float3 axis;
    float cap;
    float mix;
};
TiAtGuide ti_at_guide(float3 position,TiLobes l){
    TiAtGuide g=(TiAtGuide)0;
    if(ti_at_seed==0u || TI_RAW(18).y==0u || l.diffuse<=0.0f || l.glass>0 || l.back>0)return g;
    float4 patch=asfloat(nee_output.Load4(ti_at_shapes()+16u*(ti_at_seed-1u)));
    float3 d=patch.xyz-position;
    float d2=dot(d,d);
    if(!(d2>patch.w && patch.w>0))return g;
    float sin2=patch.w/d2;
    g.axis=d*rsqrt(d2);
    if(dot(l.n,g.axis)<=0)return g;
    g.cap=max(1e-5f,sin2/(1+sqrt(saturate(1-sin2))));
    g.mix=0.35f*l.diffuse;
    return g;
}
float ti_at_pdf(TiAtGuide g,float3 d,float pdf){
    if(g.mix<=0)return pdf;
    float q=dot(d,g.axis)>=1-g.cap?0.15915494309f/g.cap:0;
    return lerp(pdf,q,g.mix);
}
TiScatter ti_at_sample(TiAtGuide guide,TiLobes l,float3 normal,float3 view,float2 u,float2 choices,
                       float reflectionProposal,out float correction){
    correction=1;
    TiScatter x=(TiScatter)0;
    if(choices.x<guide.mix){
        float z=1-u.x*guide.cap,s,c;
        sincos(6.28318530718f*u.y,s,c);
        float3 t=ti_axis(guide.axis);
        x.dir=normalize(z*guide.axis+sqrt(saturate(1-z*z))*(t*c+cross(guide.axis,t)*s));
        if(dot(x.dir,normal)<=0)return (TiScatter)0;
        x.spread=1;
        x.pdf=ti_bsdf_pdf(l,view,x.dir,normal);
    }else{
        choices.x=(choices.x-guide.mix)/(1-guide.mix);
        x=ti_sample_lobe(l,normal,view,u,choices,false,reflectionProposal,correction);
        if(x.pdf<=0)return x;
    }
    x.pdf=x.delta!=0u?x.pdf*(1-guide.mix):ti_at_pdf(guide,x.dir,x.pdf);
    return x;
}
#endif
