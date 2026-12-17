#if TI_GUIDING
// Reprojection locates potential training points only. Fit the incident
// distribution in world space, rejecting separated or folded receivers.
// A weak or multimodal resultant falls back to the unmodified BSDF.
float4 ti_guide(uint2 p,TiHit hit,TiLobes l){
    if(TI_RAW(17).y==0u || l.diffuse<0.5f || l.glass>0 || l.back>0)return 0;
    uint2 row=uint2(0,settings.region.y);
    int2 center=int2(floor(float2(p)+0.5f+TI_LOAD(primary_hits,p+2*row).xy));
    if(any(center<0)||any(center>=int2(settings.region.xy)))return 0;
    float width=max(1e-6f,ti_camera_cone(hit.position).x);
    float radius=exp2(ceil(log2(3.0f*width)));
    float3 cell=(floor(hit.position/radius)+0.5f)*radius;
    float4 sum=0;
    float square=0;
    for(int y=-1;y<=1;y++)for(int x=-1;x<=1;x++){
        int2 q=center+int2(x,y)*2;
        if(any(q<0)||any(q>=int2(settings.region.xy)))continue;
        float4 old=TI_LOAD(guide_hits,q);
        if(dot(old.xyz,hit.normal)<0.95f || TI_LOAD(guide_hits,q+row).x!=float(hit.obj))continue;
        float4 point_ws=TI_LOAD(guide_hits,q+3*row);
        float3 delta=point_ws.xyz-hit.position;
        if(point_ws.w<=0 || abs(dot(delta,l.n))>0.35f*radius)continue;
        float3 offset=(point_ws.xyz-cell)/radius;
        float weight=saturate(1-dot(offset,offset)*0.5f);
        float4 a=TI_LOAD(guide_in,q);
        if(a.w>0 && dot(a.xyz,l.n)>0){
            weight*=sqrt(a.w);
            sum+=float4(a.xyz,1)*weight;
            square+=weight*weight;
        }
    }
    float r=length(sum.xyz);
    if(!(r>1e-7f))return 0;
    float effective=sum.w*sum.w/max(square,1e-20f);
    float strength=saturate((r/sum.w-0.55f)*2.2f)*saturate((effective-1)*0.33f);
    return float4(sum.xyz/r,0.18f*strength*l.diffuse);
}
#endif
#if TI_GUIDING || TI_PHOTONS
// Negative mixing weights encode a narrow connection proposal. Sampling
// and both MIS densities always use the absolute selection probability.
float ti_guided_pdf(float4 guide,float3 d,float pdf){
    float c=saturate(dot(guide.xyz,d));
    float c2=c*c,c4=c2*c2;
    float density=guide.w<0?20.53098766f*pow(c,128.0f):1.432394488f*c4*c4;
    return lerp(pdf,density,abs(guide.w));
}
TiScatter ti_guided_sample(float4 guide,TiLobes l,float3 g,float3 view,float2 u,float2 choices){
    TiScatter x=(TiScatter)0;
    float probability=abs(guide.w);
    if(choices.x<probability){
        float z=pow(u.x,guide.w<0?1.0f/129:1.0f/9),s,c;
        sincos(6.28318530718f*u.y,s,c);
        float3 t=ti_axis(guide.xyz);
        x.dir=z*guide.xyz+sqrt(saturate(1-z*z))*(t*c+cross(guide.xyz,t)*s);
        if(dot(x.dir,g)<=0||dot(x.dir,l.n)<=0)return (TiScatter)0;
        x.pdf=ti_bsdf_pdf(l,view,x.dir,g);
        x.spread=1;
    }else{
        choices.x=(choices.x-probability)/(1-probability);
        x=ti_sample_bsdf(l,g,view,u,choices);
        if(x.pdf<=0)return x;
    }
    x.pdf=x.delta!=0u?x.pdf*(1-probability):ti_guided_pdf(guide,x.dir,x.pdf);
    return x;
}
#endif
