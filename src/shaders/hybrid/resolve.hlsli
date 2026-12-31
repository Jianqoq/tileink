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
    float3 light=hy_unpack_reblur(TI_LOAD(hy_filtered,p).rgb);
    [branch]if(all(isfinite(light)) && m.depth<HY_NRD_RANGE)return albedo*max(0,light);
#endif
    return albedo*TI_LOAD(sunlight,hy_plane(p,2u)).rgb;
}
groupshared float4 hy_normal_depth[144];
groupshared float4 hy_receiver[144];
groupshared float hy_occlusion[144];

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
        hy_occlusion[j]=occlusion.x;
    }
    GroupMemoryBarrierWithGroupSync();
}
float hy_base_tile(uint2 p,HySurface m,float4 kernel) {
    uint home=(p.x&7u)+2u+12u*((p.y&7u)+2u);
    float sum=hy_occlusion[home];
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
            sum+=hy_occlusion[k]*w;
            weight+=w;
        }
    }
    return sum/weight;
}
#if HY_COMBINED
void hy_diffuse_signal(uint2 p) {
    uint2 packed=p;
#if HY_NRC_CHECKERBOARD
    p=hy_nrc_checker_pixel(packed);
    if(p.x>=HY_SIZE.x){
        hy_diff_signal(packed,0,0);
        return;
    }
#endif
    bool gather=hy_combined_light();
    bool tiled=gather && asfloat(TI_RAW(5u).x)>0 && all((p&~7u)+7u<HY_SIZE) && HY_AO_HALF<=2;
#if HY_NRC_CHECKERBOARD
    tiled=false;
#endif
    if(tiled)hy_load_base(p);
    float4 light=TI_LOAD(sunlight,hy_plane(p,2u));
    HySurface m=hy_load(gbuf,p);
    if(hy_rear_candidate(m) && TI_LOAD(bounce_ray,p).w<0) {
#if HY_NRC_GATHER
        light=TI_LOAD(nrc_distance,p);
#else
        light=TI_LOAD(optical,p);
#endif
    }else if(gather && m.depth<HY_NRD_RANGE && any(hy_diffuse(m)>0)){
        float4 local=TI_LOAD(ambient,p);
        float ao=tiled && local.w>0 ? hy_base_tile(p,m,HY_AO_KERNEL) : hy_resolve_ao(p,m,local);
        bool blocked=!any(light.xyz>0);
        float firstHit;
        float3 gi=hy_gather(p,m,ao,firstHit);
        // Mix hit distances in world units before REBLUR normalization.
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
    hy_diff_signal(packed,light,TI_LOAD(virtual_depth,p).x);
}
#else
#if HY_LOCAL_SAMPLES
// Local emitters are explicitly shaded at this receiver. Use their
// current samples directly; radiance reconstruction belongs to NRD.
float3 hy_local_light(uint2 p,HySurface m) {
    return hy_local_scale(m)*TI_LOAD(sunlight,hy_plane(p,any(HY_RADIANCE>0)?3u:1u)).rgb;
}
#endif
void hy_base(uint2 p) {
    bool tiled=asfloat(TI_RAW(5u).x)>0 && all((p&~7u)+7u<HY_SIZE)&& HY_AO_HALF<=2 && (TI_RAW(0u).w!=0u||TI_RAW(0u).z==12u);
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
        float3 lit=hy_unpack_reblur(TI_LOAD(hy_filtered,p).xyz);
        if(all(isfinite(lit))){
            float3 weight=hy_diffuse(m);
            if(hy_rear_candidate(m)) {
                float tag=TI_LOAD(bounce_ray,p).w;
                if(tag<0)weight=hy_unpack_rgb(-tag);
            }
            TI_STORE(p,float4(hy_clean(m.emission+direct+key+weight*max(0,lit)),1));
            return;
        }
    }
#endif
    if(TI_RAW(0u).w!=0u || TI_RAW(0u).z==12u) {
        ao=tiled && local.w>0 ? hy_base_tile(p,m,HY_AO_KERNEL) : hy_resolve_ao(p,m,local);
    }
    if(HY_FILTER_DIFFUSE)direct+=hy_resolve_diffuse(p,m);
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
    HySurface m=hy_load(gbuf,p);
#ifdef HY_DIRECT_SPECULAR_PLANE
    if(hy_filter_direct_specular(m)) {
        hy_resolved(p,m,TI_LOAD(sunlight,hy_plane(p,HY_DIRECT_SPECULAR_PLANE)));
        return;
    }
#endif
    float4 r=TI_LOAD(optical,p);
#if HY_PACK_SIGNAL
    bool opticalRecord=hy_reuse_receiver(m);
#if HY_SEPARATE_TRANSMISSION
    opticalRecord=opticalRecord || hy_rear_candidate(m);
#endif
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
    }else if(opticalRecord) {
        float4 links=TI_LOAD(records,p);
#if HY_SEPARATE_TRANSMISSION
        if(m.transmit>0 && hy_rear_candidate(m)) {
            // Sky, unsupported chains and optical side paths have no
            // unique rear receiver. Keep their radiance out of the
            // front reflection history even when they cannot use PSR.
            float3 transmitted=hy_transmission_out[p].rgb+hy_read_irradiance(links.zw);
            if(links.z<0 && links.z>HY_RESPONSE_TAG)
                transmitted+=hy_unpack_rgb(links.w)*exp2(-links.z-64.f);
            hy_transmission_out[p]=float4(hy_clean(transmitted),0);
            r.rgb+=hy_read_irradiance(links.xy);
            hy_denoise_guides(p,m);
            hy_resolved(p,m,r);
            return;
        }
#endif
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
    hy_resolved(p,m,r);
}
#endif
