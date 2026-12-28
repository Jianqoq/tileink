// Build the current-frame screen source before any ray may sample it.
#if HY_BASE || HY_COMBINED
// Direct, indirect and AO diagnostics retain their separate signals.
bool hy_combined_light() {
    uint view=TI_RAW(0u).z;
    return view!=9u && view!=11u && view!=12u;
}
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
            float w=saturate(tap.w)*hy_receiver_weight(m,origin,q,width,HY_AO_KERNEL)*exp2(-HY_AO_KERNEL.w*float(x*x+y*y));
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
#if HY_FILTERED
    float3 light=TI_LOAD(hy_filtered,p).rgb;
    [branch]if(all(isfinite(light)) && m.depth<HY_NRD_RANGE)return albedo*max(0,light);
    return albedo*TI_LOAD(sunlight,hy_plane(p,2u)).rgb;
#else
    float3 center=TI_LOAD(sunlight,hy_plane(p,2u)).rgb;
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
            if(w<=0 || TI_LOAD(ambient,q).w==0)continue;
            w*=exp2(-kernel.w*float(x*x+y*y));
            sum+=TI_LOAD(sunlight,hy_plane(q,2u)).rgb*w;
            weight+=w;
        }
    }
    return albedo*(sum/weight);
#endif
}
// Both AO and diffuse signal use the same receiver mask.
float4 hy_shared_filter(uint2 p,HySurface m,float4 local) {
    float4 kernel=HY_DIRECT_KERNEL;
    float4 sum=float4(TI_LOAD(sunlight,hy_plane(p,2u)).rgb,local.x);
    float weight=1;
    float3 origin=TI_LOAD(receivers,hy_plane(p,3u)).xyz;
    float width=hy_pixel_width(m.depth);
    [loop]for(int y=-int(kernel.x);y<=int(kernel.x);y++){
        [loop]for(int x=-int(kernel.x);x<=int(kernel.x);x++){
            int2 at=int2(p)+int2(x,y);
            if((x==0&&y==0) || any(at<0)||any(at>=int2(HY_SIZE)))continue;
            uint2 q=uint2(at);
            float4 tap=TI_LOAD(ambient,q);
            float w=saturate(tap.w)*hy_receiver_weight(m,origin,q,width,kernel)*exp2(-kernel.w*float(x*x+y*y));
            sum+=float4(TI_LOAD(sunlight,hy_plane(q,2u)).rgb,tap.x)*w;
            weight+=w;
        }
    }
    return sum/weight;
}
groupshared float4 hy_normal_depth[144];
groupshared float4 hy_receiver[144];
groupshared float4 hy_radiance[144];

void hy_load_base(uint2 p){
    uint2 tile=p&~7u;
    uint lane=(p.x&7u)+((p.y&7u)<<3u);
    [unroll]for(uint i=0;i<3u;i++) {
        uint j=lane+i*64u;
        if(j>=144u)break;
        int2 at=int2(tile)+int2(j%12u,j/12u)-2;
        uint2 q=uint2(clamp(at,0,int2(HY_SIZE)-1));
        float4 occlusion=TI_LOAD(ambient,q);
        bool valid=all(at>=0)&&all(at<int2(HY_SIZE))&&occlusion.w>0;
        hy_normal_depth[j]=TI_LOAD(gbuf,q);
        hy_receiver[j]=float4(TI_LOAD(receivers,hy_plane(q,3u)).xyz,float(valid));
        float3 rgb=0;
#if !HY_FILTERED && !HY_COMBINED
        if(HY_FILTER_DIFFUSE)rgb=TI_LOAD(sunlight,hy_plane(q,2u)).rgb;
#endif
        hy_radiance[j]=float4(rgb,occlusion.x);
    }
    GroupMemoryBarrierWithGroupSync();
}
float4 hy_base_tile(uint2 p,HySurface m,float4 kernel) {
    uint home=(p.x&7u)+2u+12u*((p.y&7u)+2u);
    float4 sum=hy_radiance[home];
    float weight=1;
    float3 origin=hy_receiver[home].xyz;
    float w0=max(1e-6f,hy_pixel_width(m.depth)*kernel.z);
    int limit=int(kernel.x);
    [loop]for(int y=-limit;y<=limit;y++) {
        [loop]for(int x=-limit;x<=limit;x++) {
            if(x==0&&y==0)continue;
            uint k=home+uint(x+12*y);
            float4 guide=hy_normal_depth[k];
            float4 tap=hy_receiver[k];
            float a=dot(m.n,guide.xyz);
            float dh=abs(dot(m.g,tap.xyz-origin));
            float w=tap.w*float(guide.w>0)*saturate((a-kernel.y)/(1-kernel.y))*saturate(1-dh/w0)
                  *exp2(-kernel.w*float(x*x+y*y));
            sum+=hy_radiance[k]*w;
            weight+=w;
        }
    }
    return sum/weight;
}
#if HY_COMBINED
void hy_diffuse_signal(uint2 p) {
    bool gather=hy_combined_light();
    bool tiled=gather && all((p&~7u)+7u<HY_SIZE) && HY_AO_HALF<=2 && asfloat(TI_RAW(5u).x)>0;
    if(tiled)hy_load_base(p);
    float4 light=TI_LOAD(sunlight,hy_plane(p,2u));
    HySurface m=hy_load(gbuf,p);
    if(gather && m.depth<HY_NRD_RANGE && any(hy_diffuse(m)>0)){
        float4 local=TI_LOAD(ambient,p);
        float ao=1;
        if(tiled) {
            if(local.w>0)ao=hy_base_tile(p,m,HY_AO_KERNEL).w;
        } else ao=hy_resolve_ao(p,m,local);
        float4 gi=hy_gather(p,m);
        light.xyz+=gi.rgb*lerp(1,ao,gi.w);
    }
    hy_signal_out[p]=float4(min(light.xyz,65504),clamp(light.w,1.e-5f,65504));
}
#else
void hy_base(uint2 p) {
    bool tiled=all((p&~7u)+7u<HY_SIZE)&& HY_AO_HALF<=2 && (TI_RAW(0u).w!=0u||TI_RAW(0u).z==12u);
#if !HY_FILTERED
    tiled=tiled && (!HY_FILTER_DIFFUSE || all(HY_DIRECT_KERNEL==HY_AO_KERNEL));
#endif
#if HY_GATHER && HY_FILTERED
    bool combined=hy_combined_light();
    tiled=tiled && !combined;
#endif
    if(tiled)hy_load_base(p);
    HySurface m=hy_load(gbuf,p);
    float4 local=TI_LOAD(ambient,p);
    float ao=1;

    float3 direct=TI_LOAD(sunlight,p).rgb;
    float3 key=TI_LOAD(sunlight,hy_plane(p,1u)).rgb*local.z;
#if HY_GATHER && HY_FILTERED
    if(combined && m.depth<HY_NRD_RANGE){
        float3 lit=TI_LOAD(hy_filtered,p).xyz;
        if(all(isfinite(lit))){
            TI_STORE(p,float4(hy_clean(m.emission+direct+key+hy_diffuse(m)*max(0,lit)),1));
            return;
        }
    }
#endif
    bool needAo=TI_RAW(0u).w!=0u || TI_RAW(0u).z==12u;
#if !HY_FILTERED
    if(HY_FILTER_DIFFUSE && all(HY_DIRECT_KERNEL==HY_AO_KERNEL)){
        if(local.w>0){
            float4 filtered;
            if(tiled)filtered=hy_base_tile(p,m,HY_DIRECT_KERNEL);
            else filtered=hy_shared_filter(p,m,local);
            direct+=filtered.rgb*hy_diffuse(m);
            if(needAo && asfloat(TI_RAW(5u).x)>0)ao=filtered.w;
        }
    }else
#endif
    {
        if(tiled){
            if(local.w>0 && asfloat(TI_RAW(5u).x)>0)ao=hy_base_tile(p,m,HY_AO_KERNEL).w;
        } else if(needAo)ao=hy_resolve_ao(p,m,local);
        if(HY_FILTER_DIFFUSE)direct+=hy_resolve_diffuse(p,m);
    }
    if(TI_RAW(0u).z==9u) {
        TI_STORE(p,float4(hy_clean(direct+key),ao));
        return;
    }
    float3 color=m.emission+direct+key;
    float3 indirect=0;
#if HY_GATHER
    float4 gi=hy_gather(p,m);
    indirect=hy_diffuse(m)*gi.rgb*lerp(1,ao,gi.w);
#endif
    color=TI_RAW(0u).z==11u?indirect:color+indirect;
    TI_STORE(p,float4(hy_clean(color),ao));
}
#endif
#endif
#if HY_RESOLVE
groupshared float4 hy_reflection[144];
groupshared float4 hy_guide[144];
groupshared float4 hy_traits[144];

void hy_cache(uint2 p) {
    uint2 tile=p&~7u;
    uint lane=(p.x&7u)+((p.y&7u)<<3);
    [unroll]for(uint i=0;i<3u;i++){
        uint id=lane+64u*i;
        if(id>=144u)break;
        int2 xy=int2(tile)+int2(id%12u,id/12u)-2;
        bool valid=all(xy>=0)&&all(xy<int2(HY_SIZE));
        uint2 q=uint2(clamp(xy,0,int2(HY_SIZE)-1));
        float4 s=TI_LOAD(optical,q);
        HySurface n=hy_load(gbuf,q);
        if(!valid||n.depth<=0||!hy_trace_specular(n))s.w=-1;
        hy_reflection[id]=s;
        hy_guide[id]=float4(n.n,n.depth);
        hy_traits[id]=float4(n.row,n.slot,n.metal,n.rough);
    }
    GroupMemoryBarrierWithGroupSync();
}
void hy_resolved(uint2 p,HySurface m,float4 ray) {
#if HY_PACK_SIGNAL
    hy_spec_signal(p,m,ray);
#endif
    TI_STORE(p,ray);
}
void hy_resolve(uint2 p) {
    bool useTile=all((p&~7u)+7u<HY_SIZE) && HY_SPEC_KERNEL.x<=2;
    if(useTile)hy_cache(p);
    HySurface m=hy_load(gbuf,p);
    float4 r=TI_LOAD(optical,p);
    // Always fill holes outside NRD's range. Within it, either provide
    // dense input or leave a sentinel for REBLUR's own hit reconstruction.
    bool nrd=TI_RAW(23u).y==2u && (r.w>=0 || (HY_REPAIR_HITS && m.depth<HY_NRD_RANGE));
    if(nrd || !hy_trace_specular(m) || m.rough<0.08f || TI_RAW(23u).y==0u || m.transmit>0){
        hy_resolved(p,m,r);
        return;
    }
    float total=0;
    float4 v=0;
    float width=2*m.depth/max(1.0f,float(HY_SIZE.y)*asfloat(TI_RAW(22u).w));
    float4 kernel=HY_SPEC_KERNEL;
    float4 weights=HY_SPEC_WEIGHT;
    int limit=int(kernel.x);
    float radius=max(weights.x,weights.y*m.rough);
    if(useTile){
        uint home=(p.x&7u)+2u+12u*((p.y&7u)+2u);
        [loop]for(int y=-limit;y<=limit;y++){
            [loop]for(int x=-limit;x<=limit;x++){
                uint k=home+uint(x+12*y);
                float4 ray=hy_reflection[k];
                float4 guide=hy_guide[k];
                float4 f=hy_traits[k];
                float nd=dot(guide.xyz,m.n);
                bool valid=ray.w>=0 && f.x==m.row && f.y==m.slot && nd>=kernel.y &&
                    abs(f.w-m.rough)<=kernel.z && abs(f.z-m.metal)<=kernel.w;
                float w=exp2(-dot(float2(x,y),float2(x,y))/(radius*radius)
                    -abs(guide.w-m.depth)/max(width*weights.z,1e-5f)-weights.w*(1-saturate(nd)));
                w=valid?w:0;
                v+=float4(ray.rgb,min(65504,ray.w))*w;
                total+=w;
            }
        }
        hy_resolved(p,m,total>0?v/total:float4(0,0,0,0));
        return;
    }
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
    hy_resolved(p,m,total>0?v/total:float4(0,0,0,0));
}
#endif
