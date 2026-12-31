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
#if !HY_FILTERED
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
    bool tiled=gather && all((p&~7u)+7u<HY_SIZE) && HY_AO_HALF<=2 && HY_DIRECT_KERNEL.x<=2;
    if(tiled)hy_load_base(p);
    float4 light=TI_LOAD(sunlight,hy_plane(p,2u));
    HySurface m=hy_load(gbuf,p);
#if !HY_NRC_GATHER
    if(hy_rear_candidate(m) && TI_LOAD(bounce_ray,p).w<0) {
        light=TI_LOAD(optical,p);
    }else
#endif
    if(gather && m.depth<HY_NRD_RANGE && any(hy_diffuse(m)>0)){
        float4 local=TI_LOAD(ambient,p);
        float ao=1;
        bool blocked=!any(light.xyz>0);
        // Prefilter the noisy demodulated direct term before adding GI.
        // Reuse tap tests and reads when the two spatial kernels coincide.
        if(local.w>0) {
            float4 filtered;
            if(tiled)filtered=hy_base_tile(p,m,HY_DIRECT_KERNEL);
            else filtered=hy_shared_filter(p,m,local);
            light.xyz=filtered.xyz;
            if(asfloat(TI_RAW(5u).x)>0) {
                if(all(HY_DIRECT_KERNEL==HY_AO_KERNEL))ao=filtered.w;
                else if(tiled)ao=hy_base_tile(p,m,HY_AO_KERNEL).w;
                else ao=hy_resolve_ao(p,m,local);
            }
        }
        float firstHit;
        float3 gi=hy_gather(p,m,ao,firstHit);
        // RELAX scales its prepass with the distance in the diffuse signal.
        // Mix the two distances by energy (NRD integration guide, D1/D35).
        // Interpolate inverse distance so a sky sample cannot force a full
        // blur radius over a nearby blocker. Zero and sheet tags are not hits.
        if(firstHit>0 && light.w>0) {
            float directY=ti_luma(light.xyz);
            float w=min(0.5f,directY/(directY+ti_luma(gi)+1e-10f));
            float a=clamp(firstHit,1e-5f,65504.f);
            float b=clamp(light.w,1e-5f,65504.f);
            // Preserve direct contact even when the blocked light has
            // zero energy. Weighting by radiance alone loses its range.
            light.w=blocked ? min(a,b) : a*b/(b*(1-w)+a*w);
        }
        light.xyz+=gi;
    }
    hy_signal_out[p]=float4(min(light.xyz,65504),clamp(light.w,1.e-5f,65504));
}
#else
#if HY_GATHER && HY_FILTERED
// RELAX checks the immediate neighbors (D8 in the research credits). A
// shared probe can light up that whole neighborhood. Check support two
// 2x2 probe footprints away, before restoring albedo or adding highlights.
float3 hy_diffuse_support(uint2 p,float3 lit) {
    const int stepPixels=4;
    int2 dx=int2(stepPixels,0),dy=dx.yx;
    int2 lo=int2(p)-stepPixels,hi=int2(p)+stepPixels;
    if(any(lo<0) || any(hi>=int2(HY_SIZE)))return lit;
    float peak=0;
    [unroll]for(uint i=0;i<4u;i++) {
        int2 offset=i<2u?dx:dy;
        uint2 tap=uint2(int2(p)+((i&1u)!=0u?offset:-offset));
        float3 neighbor=TI_LOAD(hy_filtered,tap).rgb;
        if(!all(isfinite(neighbor)))return lit;
        peak=max(peak,ti_luma(neighbor));
    }
    float center=ti_luma(lit);
    // Only limit a strict peak. Never import a neighbor's color or
    // replace a lone valid receiver with a black/empty neighborhood.
    if(center>peak && peak>0)lit*=peak/center;
    return lit;
}
#endif
#if HY_LOCAL_SAMPLES
// (x+3*y) mod 8 covers all eight groups in a 3x3 footprint. Only the
// two opposite corners repeat, so each of those receives half weight.
float3 hy_local_light(uint2 p,HySurface m) {
    float4 center=TI_LOAD(sunlight,hy_plane(p,any(HY_RADIANCE>0)?3u:1u));
    if(center.w==0)return 0;
    float4 sum=0;
    float4 kernel=HY_DIRECT_KERNEL;
    [loop]for(int y=-1;y<=1;++y) {
        [loop]for(int x=-1;x<=1;++x) {
            uint2 q=uint2(int2(p)+int2(x,y));
            if(any(q>=HY_SIZE))continue;
            float4 c=TI_LOAD(sunlight,hy_plane(q,any(HY_RADIANCE>0)?3u:1u));
            if(c.w==0)continue;
            HySurface n=hy_load(gbuf,q);
            if(n.slot!=m.slot || abs(n.depth-m.depth)>0.02f*m.depth ||
               dot(m.n,n.n)<kernel.y)continue;
            sum+=c*(x==y&&x!=0?1:2);
        }
    }
    return hy_local_scale(m)*sum.rgb/max(1,sum.w);
}
#endif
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
#if HY_LOCAL_SAMPLES
    direct+=hy_local_light(p,m);
#endif
    float3 key=any(HY_RADIANCE>0)?TI_LOAD(sunlight,hy_plane(p,1u)).rgb*local.z:0;
#if HY_GATHER && HY_FILTERED
    if(combined && m.depth<HY_NRD_RANGE){
        float3 lit=TI_LOAD(hy_filtered,p).xyz;
        if(all(isfinite(lit))){
            float3 weight=hy_diffuse(m);
            if(hy_rear_candidate(m)) {
                float tag=TI_LOAD(bounce_ray,p).w;
                if(tag<0)weight=hy_unpack_rgb(-tag);
            }
#if !HY_PIXEL_GI
            if(HY_DIFFUSE_SUPPORT>=0 && TI_RAW(0u).w!=0u && any(weight>0) && !hy_rear_candidate(m)) {
                lit=hy_diffuse_support(p,lit);
                lit=hy_joint_support(p,m,max(0,lit),HY_DIFFUSE_SUPPORT);
            }
#endif
            TI_STORE(p,float4(hy_clean(m.emission+direct+key+weight*max(0,lit)),1));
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
    float firstHit;
    float3 gi=hy_gather(p,m,ao,firstHit);
    indirect=hy_diffuse(m)*gi;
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
        if(!valid||n.depth<=0||!hy_spatial_donor(n))s.w=-1;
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
#if HY_PACK_SIGNAL
float2 hy_guide_uv(uint packed) {
    return float2(packed&511u,(packed>>9u)&511u)/511.f;
}
float3 hy_guide_normal(uint packed) {
    float2 uv=hy_guide_uv(packed)-0.5f;
    float2 xy=float2(uv.x-uv.y,uv.x+uv.y);
    float z=max(0,1-abs(xy.x)-abs(xy.y));
    return normalize(float3(xy,(packed&0x40000u)!=0u?-z:z));
}
float hy_slope_delta(uint2 p,HySurface pane,float3 n) {
    HySurface adjacent=hy_load(gbuf,p);
    if(adjacent.transmit==0 || !hy_reuse_receiver(adjacent) ||
       pane.slot!=adjacent.slot || pane.row!=adjacent.row)return 0;
    float tag=TI_LOAD(records,p).z;
    if(tag>HY_RESPONSE_TAG)return 0;
    float3 d=hy_guide_normal(uint(HY_RESPONSE_TAG-tag))-n;
    return dot(d,d);
}
#endif
void hy_resolve(uint2 p) {
    bool useTile=all((p&~7u)+7u<HY_SIZE) && HY_SPEC_KERNEL.x<=2;
    if(useTile)hy_cache(p);
    HySurface m=hy_load(gbuf,p);
    float4 r=TI_LOAD(optical,p);
#if HY_PACK_SIGNAL
    // D105. Map a transmitted GGX lobe to the equivalent reflected
    // angular footprint used by the specular filter (Walter et al.).
    if(TI_RAW(20u).w>0u && m.transmit>0 && m.rough>=0.08f && (m.boundary&2u)!=0u
       && TI_RAW(23u).z!=0u && m.depth>0 && m.depth<HY_NRD_RANGE && hy_trace_specular(m)) {
        float3 v=normalize(HY_CAMERA-TI_LOAD(receivers,hy_plane(p,3u)).xyz);
        float ci=saturate(dot(v,m.n)),ct;
        float eta=(m.boundary&1u)!=0u?rcp(m.eta):m.eta;
        float f=ti_glass_fresnel(ci,eta,ct);
        float t=(1-m.metal)*m.transmit*(1-f)*ti_luma(m.color);
        float a=ti_luma(hy_interface(m,ci,m.transmit,f));
        if(ct>0 && ci>0 && t>0){
            float k=ct-eta*ci;
            float jac=saturate(k*k/(4*ct*ci));
            // Match peak density in a common angular frame. GGX peak
            // scales as 1/alpha^2, with alpha = roughness^2. This only
            // changes the NRD guide and corresponding hit normalization.
            // The Snell correction applies to directional features. For
            // diffuse interior lighting retain the original filter width.
            float matteLight=TI_LOAD(records,p).w;
            m.rough*=lerp(sqrt(sqrt(jac*(a+t)/(a*jac+t))),1.f,matteLight);
            hy_denoise_guides(p,m);
        }
    }else if(hy_reuse_receiver(m)) {
        float4 links=TI_LOAD(records,p);
        // Glass still needs foreground guides for its own reflection.
        // Replaced mirrors keep the virtual receiver for both filters.
        if(hy_rear_candidate(m) && links.w>=0)hy_denoise_guides(p,m);
        r.rgb+=hy_read_irradiance(links.xy)+hy_read_irradiance(links.zw);
        if(links.z<0 && m.transmit==0) {
            r.rgb/=hy_unpack_rgb(links.w);
        } else if(links.z<=HY_RESPONSE_TAG) {
            uint normal=uint(HY_RESPONSE_TAG-links.z);
            float2 uv=hy_guide_uv(normal);
            float3 n=hy_guide_normal(normal);
            r.rgb/=hy_unpack_rgb(links.w);
            float variance=hy_slope_delta(min(p+uint2(1,0),HY_SIZE-1u),m,n)
                          +hy_slope_delta(min(p+uint2(0,1),HY_SIZE-1u),m,n);
            // Flat receivers need no wider kernel than the glass reflection.
            // Account for the hidden lobe when the change of its normal over
            // one pixel exceeds the pane's GGX slope width.
            float alpha=max(m.rough*m.rough,1.e-6f);
            float width=float(normal>>19u)/15.f;
            m.rough=lerp(m.rough,max(m.rough,width),variance/(variance+alpha*alpha));
            float rough=max(m.rough,1.5f/512);
            float z=0.5f+0.5f*((normal&0x40000u)!=0u?-rough:rough);
            hy_normal_out[p]=float4(uv,z,HY_CLASS_GUIDE?2.f/3.f:0);
        }
    }
#endif
    // In spatial reconstruction use the same footprint for traced and
    // missing samples. Preserve raw hits and holes for SDK reconstruction.
    bool nrd=TI_RAW(23u).y==2u && HY_REPAIR_HITS && (r.w>=0 || m.depth<HY_NRD_RANGE);
    if(nrd || !hy_spatial_donor(m) || TI_RAW(23u).y==0u){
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
            if(n.depth<=0 || n.row!=m.row || n.slot!=m.slot || !hy_spatial_donor(n))continue;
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
