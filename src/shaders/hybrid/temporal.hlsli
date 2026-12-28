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
bool hy_accept(uint2 p,uint2 q,HySurface m){
    float4 pos=TI_LOAD(receivers,hy_plane(p,3u));
    if(pos.w<=0)return m.depth<=0 && TI_LOAD(previous_g,q).w<=0;
    float z=hy_project(16u,pos.xyz).w;
    float4 prior=TI_LOAD(previous_g,q);
    float4 ids=TI_LOAD(previous_g,hy_tile(q,5u));
    return z>0 && abs(prior.w-z)<max(0.001f,0.0125f*z) && dot(prior.xyz,m.n)>0.92f &&
           ids.w==m.slot && ids.y==m.row;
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
    float nearest=m.depth>0?m.depth:HY_INF;
    // Gather a narrow reconstruction and dilate foreground motion at edges.
    [unroll]for(int y=-1;y<=1;y++){
        [unroll]for(int x=-1;x<=1;x++){
            uint2 q=hy_clamp(int2(p)+int2(x,y));
            float d=TI_LOAD(gbuf,q).w;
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
        float2 motion=velocity+jitter-asfloat(TI_RAW(22u).xy);
        float2 q=float2(dstPixel)+motion*scale;
        float2 check=float2(p)+velocity;
        if(all(q>=-0.5f) && all(q<size-0.5f) && hy_inside(check)) {
            if(hy_accept(p,uint2(check+0.5f),m)) {
            float3 prior=hy_yc(hy_previous(q));
            mu*=1.0f/9;
            float3 sigma=sqrt(max(0,sq/9-mu*mu));
            float3 ext=sigma*1.5f;
            float3 capped=clamp(prior,max(lo,mu-ext),min(hi,mu+ext));
            float lum=hy_yc(color).x;
            float mismatch=saturate(abs(lum-prior.x)/(0.01f+max(lum,prior.x)));
            float reactive=max(m.transmit,saturate(max(m.emission.x,max(m.emission.y,m.emission.z))));
            float trust=(edge?0.35f:0.9f)*exp2(-length(motion)/32)*(1-0.65f*mismatch)*(1-reactive*0.75f);
            color=lerp(color,hy_rgb(capped),trust);
            }
        }
    }
    TI_STORE(dstPixel,float4(hy_clean(color),1));
}
