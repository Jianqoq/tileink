#if TI_GUIDING
// Reproject a small screen-space neighborhood and fit a power-cosine
// proposal to measured incident energy. A zero or ambiguous resultant
// falls back to the BSDF. The field is frozen during an entire frame.
float4 ti_guide(uint2 p,TiHit hit,TiLobes l){
    if(TI_RAW(17).y==0u || l.diffuse<0.5f || l.glass>0 || l.back>0)return 0;
    uint2 row=uint2(0,settings.region.y);
    int2 center=int2(floor(float2(p)+0.5f+TI_LOAD(primary_hits,p+2*row).xy));
    float4 sum=0;
    for(int y=-1;y<=1;y++)for(int x=-1;x<=1;x++){
        int2 q=center+int2(x,y)*2;
        if(any(q<0)||any(q>=int2(settings.region.xy)))continue;
        float4 old=TI_LOAD(guide_hits,q);
        if(dot(old.xyz,hit.normal)<0.95f || TI_LOAD(guide_hits,q+row).x!=float(hit.obj))continue;
        float4 a=TI_LOAD(guide_in,q);
        if(a.w>0 && dot(a.xyz,l.n)>0)sum+=float4(a.xyz,1)*sqrt(a.w);
    }
    float r=length(sum.xyz);
    if(!(r>1e-7f))return 0;
    float strength=saturate((r/sum.w-0.55f)*2.2f);
    return float4(sum.xyz/r,0.22f*strength*l.diffuse);
}
float ti_guided_pdf(float4 guide,float3 d,float pdf){
    float c=saturate(dot(guide.xyz,d));
    float c2=c*c,c4=c2*c2;
    return lerp(pdf,1.432394488f*c4*c4,guide.w);
}
TiScatter ti_guided_sample(float4 guide,TiLobes l,float3 g,float3 view,float2 u,float2 choices){
    TiScatter x=(TiScatter)0;
    if(choices.x<guide.w){
        float z=pow(u.x,1.0f/9),s,c;
        sincos(6.28318530718f*u.y,s,c);
        float3 t=ti_axis(guide.xyz);
        x.dir=z*guide.xyz+sqrt(saturate(1-z*z))*(t*c+cross(guide.xyz,t)*s);
        if(dot(x.dir,g)<=0||dot(x.dir,l.n)<=0)return (TiScatter)0;
        x.pdf=ti_bsdf_pdf(l,view,x.dir,g);
        x.spread=1;
    }else{
        choices.x=(choices.x-guide.w)/(1-guide.w);
        x=ti_sample_bsdf(l,g,view,u,choices);
        if(x.pdf<=0)return x;
    }
    x.pdf=x.delta!=0u?x.pdf*(1-guide.w):ti_guided_pdf(guide,x.dir,x.pdf);
    return x;
}
#endif
