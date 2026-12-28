// Build the current-frame screen source before any ray may sample it.
#if HY_BASE
// Only reconstruct the scalar horizon integral. Never smooth irradiance,
// albedo, key visibility or the rendered image across a silhouette.
float hy_resolve_ao(uint2 p,HySurface m,float4 local) {
    if(local.w==0 || asfloat(TI_RAW(5u).x)<=0)return 1;
    float3 origin=TI_LOAD(receivers,hy_plane(p,3u)).xyz;
    float width=hy_pixel_width(m.depth);
    float sum=local.x,weight=1;
    [loop]for(int y=-HY_AO_HALF;y<=HY_AO_HALF;y++) {
        [loop]for(int x=-HY_AO_HALF;x<=HY_AO_HALF;x++) {
            int2 at=int2(p)+int2(x,y);
            if((x==0 && y==0) || any(at<0) || any(at>=int2(HY_SIZE)))continue;
            uint2 q=uint2(at);
            float4 tap=TI_LOAD(ambient,q);
            float w=tap.w*hy_receiver_weight(m,origin,q,width,HY_AO_KERNEL)*exp2(-HY_AO_KERNEL.w*float(x*x+y*y));
            sum+=tap.x*w;
            weight+=w;
        }
    }
    return sum/weight;
}
// Filter the reservoir's diffuse signal in lighting space, never base color.
float3 hy_resolve_diffuse(uint2 p,HySurface m) {
    float3 albedo=hy_diffuse(m);
    if(!HY_FILTER_DIFFUSE || !any(albedo>0))return 0;
    float3 center=TI_LOAD(sunlight,hy_plane(p,2u)).rgb;
#if HY_FILTERED
    float3 light=TI_LOAD(hy_filtered,p).rgb;
    return albedo*(all(isfinite(light)) && m.depth<HY_NRD_RANGE?max(0,light):center);
#else
    float3 origin=TI_LOAD(receivers,hy_plane(p,3u)).xyz;
    float width=hy_pixel_width(m.depth);
    float4 kernel=HY_DIRECT_KERNEL;
    int limit=int(kernel.x);
    float3 sum=center;
    float weight=1;
    [loop]for(int y=-limit;y<=limit;y++) {
        [loop]for(int x=-limit;x<=limit;x++) {
            int2 at=int2(p)+int2(x,y);
            if((x==0 && y==0) || any(at<0) || any(at>=int2(HY_SIZE)))continue;
            uint2 q=uint2(at);
            float w=hy_receiver_weight(m,origin,q,width,kernel);
            if(w<=0 || !any(hy_diffuse(hy_load(gbuf,q))>0))continue;
            w*=exp2(-kernel.w*float(x*x+y*y));
            sum+=TI_LOAD(sunlight,hy_plane(q,2u)).rgb*w;
            weight+=w;
        }
    }
    return albedo*(sum/weight);
#endif
}
void hy_base(uint2 p) {
    HySurface m=hy_load(gbuf,p);
    float4 local=TI_LOAD(ambient,p);
    float ao=1;
    if(TI_RAW(0u).w!=0u || TI_RAW(0u).z==12u)ao=hy_resolve_ao(p,m,local);
    float3 direct=TI_LOAD(sunlight,p).rgb;
    float3 key=TI_LOAD(sunlight,hy_plane(p,1u)).rgb*local.z;
    if(HY_FILTER_DIFFUSE)direct+=hy_resolve_diffuse(p,m);
    if(TI_RAW(0u).z==9u) {
        TI_STORE(p,float4(hy_clean(direct+key),ao));
        return;
    }
    float3 color=m.emission+direct+key;
    if(TI_RAW(0u).w!=0u) {
        float4 gi=TI_LOAD(irradiance,p);
        color+=gi.rgb*lerp(1,ao,gi.w);
    }
    TI_STORE(p,float4(hy_clean(color),ao));
}
#endif
#if HY_RESOLVE
void hy_resolve(uint2 p) {
    HySurface m=hy_load(gbuf,p);
    float4 r=TI_LOAD(optical,p);
    // Always fill holes outside NRD's range. Within it, either provide
    // dense input or leave a sentinel for REBLUR's own hit reconstruction.
    bool nrd=TI_RAW(23u).y==2u && (r.w>=0 || (HY_REPAIR_HITS && m.depth<HY_NRD_RANGE));
    if(nrd || !hy_trace_specular(m) || m.rough<0.08f || TI_RAW(23u).y==0u || m.transmit>0){
        TI_STORE(p,r);
        return;
    }
    float total=0;
    float4 v=0;
    float width=2*m.depth/max(1.0f,float(HY_SIZE.y)*asfloat(TI_RAW(22u).w));
    float4 kernel=HY_SPEC_KERNEL;
    float4 weights=HY_SPEC_WEIGHT;
    int limit=int(kernel.x);
    float radius=max(weights.x,weights.y*m.rough);
    [loop]for(int y=-limit;y<=limit;y++) {
        [loop]for(int x=-limit;x<=limit;x++) {
            int2 at=int2(p)+int2(x,y);
            if(any(at<0)||any(at>=int2(HY_SIZE)))continue;
            uint2 q=uint2(at);
            float4 ray=TI_LOAD(optical,q);
            if(ray.w<0)continue;
            HySurface n=hy_load(gbuf,q);
            if(n.depth<=0 || n.row!=m.row || n.slot!=m.slot || !hy_trace_specular(n))continue;
            float nd=dot(n.n,m.n);
            if(nd<kernel.y || abs(n.rough-m.rough)>kernel.z || abs(n.metal-m.metal)>kernel.w)continue;
            float w=exp2(-dot(float2(x,y),float2(x,y))/(radius*radius)
                -abs(n.depth-m.depth)/max(width*weights.z,1e-5f)-weights.w*(1-saturate(nd)));
            v+=float4(ray.rgb,min(65504,ray.w))*w;
            total+=w;
        }
    }
    TI_STORE(p,total>0?v/total:float4(0,0,0,0));
}
#endif
