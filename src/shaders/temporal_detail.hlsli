// RGBA contains the unsharpened NW, NE, SW, SE luma sites. Interpolate
// across the packed word boundary first, then between rows. This reproduces
// a bilinear gather on the doubled grid using four loads instead of sixteen.
float4 detail_row(float4 a,float4 b,float f){
    return MIX(MIX(a,float4(a.y,b.x,a.w,b.z),saturate(f)),b,saturate(f-1.0f));
}
float4 detail_sites(IMAGE img,float2 at,int2 size){
    int2 p=int2(floor(at));
    float2 f=2.0f*(at-float2(p));
    float4 a=detail_row(texel(img,p,size),texel(img,p+int2(1,0),size),f.x);
    float4 b=detail_row(texel(img,p+int2(0,1),size),texel(img,p+1,size),f.x);
    return MIX(MIX(a,float4(a.zw,b.xy),saturate(f.y)),b,saturate(f.y-1.0f));
}
void detail_resolve(int2 p,Params cfg,IMAGE img,IMAGE native_history,IMAGE previous,
                    DETAIL_OUT next,DETAIL_OUT display,int2 output_size,float4 base,float4 reprojection){
    int2 size=int2(cfg.extent.xy);
    bool settled=reprojection.w<0.0f;
    bool expand=any(output_size!=size);
    float trust=reprojection.z*(1.0f-saturate(reprojection.w));
    float2 at=reprojection.xy;
    float speed=length(at-float2(p));
    float4 raw=settled?base:FETCH(img,p);
    float4 north=texel(img,p-int2(0,1),size),south=texel(img,p+int2(0,1),size);
    float4 west=texel(img,p-int2(1,0),size),east=texel(img,p+int2(1,0),size);
    float4 hw=west,he=east,hn=north,hs=south;
    if(trust>0.0f){
        hw=linear_sample(native_history,at-float2(1,0),size);
        he=linear_sample(native_history,at+float2(1,0),size);
        hn=linear_sample(native_history,at-float2(0,1),size);
        hs=linear_sample(native_history,at+float2(0,1),size);
    }
    float4 low=min(base,min(min(hw,he),min(hn,hs)));
    float4 high=max(base,max(max(hw,he),max(hn,hs)));
    float center=luma(base);
    float4 sites;
    if(settled){
        sites=FETCH(previous,p);
    }else{
        float4 dx=cfg.jitter.x+float4(-0.25f,0.25f,-0.25f,0.25f);
        float4 dy=cfg.jitter.y+float4(-0.25f,-0.25f,0.25f,0.25f);
        float4 weight=exp2(-8.0f*(dx*dx+dy*dy));
        sites=center+(luma(raw)-center)*weight;
        if(trust>0.0f){
            float4 taps=float4(luma(west),luma(east),luma(north),luma(south));
            float lower=min(min(taps.x,taps.y),min(taps.z,taps.w));
            float upper=max(max(taps.x,taps.y),max(taps.z,taps.w));
            float4 prior=clamp(detail_sites(previous,at,size),min(min(lower,center),luma(raw)),max(max(upper,center),luma(raw)));
            float4 update=saturate(1.0f/(1.0f+float(cfg.extent.w))+weight*0.24f+0.035f*speed);
            sites=MIX(sites,prior,trust*(1.0f-update));
        }
    }
    STORE_DETAIL(next,p,sites);
    float mean=dot(sites,float4(0.25f,0.25f,0.25f,0.25f));
    // A high second derivative alone also marks a flickering thin post.
    // Prefer persistent, oriented steps with coherent opposite neighbours.
    float contrast=luma(high)-luma(low);
    float coherence=saturate(max(abs(luma(hw)-luma(he)),abs(luma(hn)-luma(hs)))/max(0.01f,contrast));
    float confidence=trust*(1.0f-smoothstep(0.04f,0.18f,abs(mean-center)));
    float gain=confidence*smoothstep(0.04f,0.24f,contrast)*(0.85f+0.15f*coherence)*(1.0f-smoothstep(0.8f,4.0f,speed));
    float3 residual=base.rgb-0.25f*(hw+he+hn+hs).rgb;
    // Suppress small oscillations about a reliable reprojection without
    // carrying the old surface through a newly revealed silhouette.
    float3 correction=float3(0,0,0);
    if(confidence>0.0f && !settled){
        float3 delta=linear_sample(native_history,at,size).rgb-base.rgb;
        float amplitude=max(abs(delta.r),max(abs(delta.g),abs(delta.b)));
        correction=delta*(0.32f*confidence*(1.0f-smoothstep(0.012f,0.045f,amplitude)));
    }
    float3 rgb=base.rgb+correction+gain*(0.42f*residual+0.56f*(mean-center));
    float4 result=float4(clamp(rgb,low.rgb,min(high.rgb,float3(base.a,base.a,base.a))),base.a);
    if(!expand){
        STORE_DETAIL(display,p,result);
        return;
    }
    // Keep chroma and coverage premultiplied. Reconstruct the four outputs
    // from a local slope and the site-specific temporal residual. Odd output
    // extents have an incomplete last row or column.
    float4 gx=(he-hw)*0.125f,gy=(hs-hn)*0.125f;
    for(int i=0;i<4;i++){
        int2 q=int2(i%2,i/2);
        int2 dst=p*2+q;
        if(any(dst>=output_size))continue;
        float4 value=clamp(result+gx*float(2*q.x-1)+gy*float(2*q.y-1),low,high);
        value.rgb+=confidence*0.65f*(sites[i]-mean);
        value.rgb=clamp(value.rgb,float3(0,0,0),float3(value.a,value.a,value.a));
        STORE_DETAIL(display,dst,value);
    }
}
#undef STORE_DETAIL
#undef DETAIL_OUT
