// Temporal super-resolution. History is linear, in unjittered display
// coordinates. The G-buffer and both projections retain the actual jitter.
float3 hy_yc(float3 rgb) {
    return float3(dot(rgb,float3(0.25f,0.5f,0.25f)),0.5f*(rgb.r-rgb.b),
                  0.5f*rgb.g-0.25f*(rgb.r+rgb.b));
}
float3 hy_rgb(float3 a){return float3(a.x+a.y-a.z,a.x+a.z,a.x-a.y-a.z);}
uint2 hy_clamp(int2 q){return uint2(clamp(q,0,int2(HY_SIZE)-1));}
uint2 hy_output_pixel(int2 q){return uint2(clamp(q,0,int2(TI_RAW(24u).yz)-1));}
float3 hy_previous(float2 q) {
    int2 a=int2(floor(q));
    float2 f=frac(q);
    return lerp(lerp(TI_LOAD(previous_hdr,hy_output_pixel(a)).xyz,TI_LOAD(previous_hdr,hy_output_pixel(a+int2(1,0))).xyz,f.x),
                lerp(TI_LOAD(previous_hdr,hy_output_pixel(a+int2(0,1))).xyz,TI_LOAD(previous_hdr,hy_output_pixel(a+1)).xyz,f.x),f.y);
}
bool hy_accept(uint2 p,uint2 q,HySurface m,out float axial){
    axial=0;
    float4 pos=TI_LOAD(receivers,hy_plane(p,3u));
    if(pos.w<=0)return m.depth<=0 && TI_LOAD(previous_g,q).w<=0;
    float z=hy_project(16u,pos.xyz).w;
    // Forward camera travel can leave the center pixel stationary.
    axial=abs(z-m.depth)*asfloat(TI_RAW(22u).w)*HY_SIZE.y/(2*max(m.depth,0.0001f));
    float4 prior=TI_LOAD(previous_g,q);
    HySurface old=hy_load(previous_g,q);
    return z>0 && abs(prior.w-z)<max(0.001f,0.0125f*z) && dot(prior.xyz,m.n)>0.92f &&
           old.slot==m.slot && old.row==m.row;
}
void hy_temporal(uint2 dstPixel) {
    float2 size=float2(TI_RAW(24u).yz);
    float2 scale=size/float2(HY_SIZE);
    float2 jitter=asfloat(TI_RAW(1u).zw);
    float2 samplePos=(float2(dstPixel)+0.5f)/scale-0.5f+jitter;
    uint2 p=hy_clamp(int2(floor(samplePos+0.5f)));
    HySurface m=hy_load(gbuf,p);
    float3 lo=HY_INF,hi=-HY_INF,mu=0,sq=0,color=0;
    float weight=0;
    uint2 front=p;
    float nearest=m.depth>0?m.depth:HY_INF,farthest=0;
    // Gather a narrow reconstruction and dilate foreground motion at edges.
    [unroll]for(int y=-1;y<=1;y++){
        [unroll]for(int x=-1;x<=1;x++){
            uint2 q=hy_clamp(int2(p)+int2(x,y));
            float d=TI_LOAD(gbuf,q).w;
            farthest=max(farthest,d);
            if(d>0 && d<nearest){front=q;nearest=d;}
            float3 c=TI_LOAD(linear_now,q).xyz;
            float3 yc=hy_yc(c);
            lo=min(lo,yc);hi=max(hi,yc);
            mu+=yc;sq+=yc*yc;
            float2 delta=float2(p)+float2(x,y)-samplePos;
            float w=exp2(-4*dot(delta,delta));
            color+=c*w;
            weight+=w;
        }
    }
    color/=weight;
    if(HY_HISTORY){
        bool edge=nearest<m.depth*0.98f;
        uint2 src=edge?front:p;
        float2 velocity=m.depth>0?TI_LOAD(receivers,hy_plane(src,2u)).xy:hy_sky_velocity(src);
        float2 jitterDelta=jitter-asfloat(TI_RAW(22u).xy);
        float2 motion=velocity+jitterDelta;
        float2 q=float2(dstPixel)+motion*scale;
        float2 check=float2(p)+velocity;
        if(all(q>=-0.5f) && all(q<size-0.5f) && hy_inside(check)) {
            float axial;
            bool same=hy_accept(p,uint2(check+0.5f),m,axial);
            // At a depth discontinuity two jitter samples of one pixel
            // can legitimately see different surfaces. Limit this exception
            // to subpixel footprints and fade it out with real motion,
            // including travel along the viewing axis.
            float radius2=min(0.25f,dot(jitterDelta,jitterDelta));
            float travel2=max(dot(motion,motion),axial*axial);
            bool partial=nearest<farthest*0.98f && travel2<radius2;
            if(same || partial) {
                float3 prior=hy_yc(hy_previous(q));
                mu*=1.0f/9;
                float3 sigma=sqrt(max(0,sq/9-mu*mu));
                float3 ext=sigma*1.5f;
                float3 capped=clamp(prior,max(lo,mu-ext),min(hi,mu+ext));
                float3 current=hy_yc(color);
                float lum=current.x;
                float mismatch=saturate(abs(lum-prior.x)/(0.01f+max(lum,prior.x)));
                // A fixed pane should not reject valid history just because
                // it transmits light. Keep the motion response and clamp to
                // the current neighborhood even for a stationary camera.
                float moving=saturate(2*max(length(motion),axial));
                float reactive=max(m.transmit*moving,saturate(max(m.emission.x,max(m.emission.y,m.emission.z))));
                float trust=lerp(0.9f,edge?0.35f:0.9f,moving)*exp2(-length(motion)/32)*(1-0.65f*mismatch)*(1-reactive*0.75f);
                if(same) {
                    // A single noisy center sample is weak evidence of a
                    // lighting change. Check all three components against
                    // the current neighborhood before trusting it.
                    float3 delta=abs(current-prior);
                    float diff=max(delta.x,max(delta.y,delta.z))/max(1e-6f,lum+prior.x);
                    bool supported=all(prior>=lo) && all(prior<=hi);
                    float stable=(1-moving)*(1-reactive);
                    if(!supported)stable*=1-smoothstep(1.f/16,1.f/3,diff);
                    // Allow luma variance at a static receiver. No constant
                    // padding, so uniform relighting takes effect immediately.
                    float3 keep=clamp(prior,lo,hi);
                    keep.x=clamp(prior.x,min(lo.x,mu.x-2.5f*sigma.x),max(hi.x,mu.x+2.5f*sigma.x));
                    // After a history reset a single noisy frame must not
                    // receive the weight of a fully converged history.
                    float accumulated=1-rcp(min(32.f,1.f+float(HY_FRAME)));
                    trust=lerp(trust,accumulated,stable);
                    capped=lerp(capped,keep,stable);
                } else {
                    trust=0.9f*saturate(1-travel2/max(radius2,1.e-8f))*(1-reactive*0.75f);
                    capped=clamp(prior,max(lo,mu-2*sigma),min(hi,mu+2*sigma));
                }
                color=lerp(color,hy_rgb(capped),trust);
            }
        }
    }
    TI_STORE(dstPixel,float4(hy_clean(color),1));
}
