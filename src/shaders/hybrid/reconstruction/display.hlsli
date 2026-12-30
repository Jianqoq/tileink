
// [H15] One reconstruction step. Normalized screen-space motion maps
// current -> previous, excluding the subpixel offsets on both projections.
#if STAGE_prepare_display
void prepare_display(uint2 p){
    float z=tag_h(p).w;
    float2 mv=motion_h(p)/float2(SIZE);
    float bias=0, optical_disagreement=0;
#if DISPLAY_PSR
    SurfaceH surface=surface_h(p);
    float4 guide=TI_LOAD(optical_psr,p+uint2(0,SIZE.y));
    if(planar_mirror_h(surface)&&guide.z>0){
        z=guide.z;
        mv=guide.xy;
        if(any(abs(mv)>1))optical_disagreement=-1;
    }
#endif
#if TRANSMISSION_BIAS
    // H39. Where two optical layers move differently, resolve their
    // discontinuity from the current camera sample. Include the one-pixel
    // junction even when the planar replay has no diffuse receiver there.
    if(settings.options.z!=0u&&surface.glass>0&&surface.rough==0){
        float2 glass=mv*float2(SIZE);
        float own=guide.z>0?saturate(2*length(guide.xy*float2(SIZE)-glass)-1):0;
        optical_disagreement=own;
        uint object=uint(receiver(p,1u).x);
        const int2 offsets[4]={int2(-1,0),int2(1,0),int2(0,-1),int2(0,1)};
        [unroll]for(uint i=0u;i<4u;++i){
            int2 q=int2(p)+offsets[i];
            if(!inside_view(q)||uint(receiver(uint2(q),1u).x)!=object)continue;
            float4 other=TI_LOAD(optical_psr,uint2(q)+uint2(0,SIZE.y));
            float limit=max(2*pixel_width(guide.z),.01*guide.z);
            if(guide.z<=0||other.z<=0||abs(other.z-guide.z)>limit||(other.w<0)!=(guide.w<0)){
                float neighbor=other.z>0?saturate(2*length(other.xy*float2(SIZE)-motion_h(uint2(q)))-1):0;
                bias=max(bias,max(own,neighbor));
            }
        }
    }
#endif
    float near_z=asfloat(TI_RAW(42).z);
    float far_z=OCC.w;
    float device_z=z<=0?0:saturate((near_z/z)*(far_z-z)/(far_z-near_z));
    hy_motion_out[p]=float4(clamp(mv,-65504.,65504.),bias,optical_disagreement);
    hy_depth_out[p]=float4(device_z,0,0,0);
    hy_hdr_out[p]=float4(min(sane(TI_LOAD(hdr,p).xyz),65504.),1);
}
#elif STAGE_finish_display
#if TRANSMISSION_BIAS
// H41. Current-neighborhood history clipping (Yang, Liu and Salvi).
// Keep the optical receiver and medium fixed when validating DLAA luma.
float3 validate_optical_history_h(uint2 p,float3 color){
    float receiver_key=TI_LOAD(coverage_receivers,p).w;
    if(receiver_key==0)return color;
    uint pane=uint(receiver(p,1u).x);
    float3 center=sane(TI_LOAD(hdr,p).rgb);
    float lo=ti_luma(center),hi=lo;
    bool supported=false;
    [unroll]for(int y=-1;y<=1;++y){
        [unroll]for(int x=-1;x<=1;++x){
            int2 q=int2(p)+int2(x,y);
            if((x==0&&y==0)||!inside_view(q))continue;
            if(TI_LOAD(coverage_receivers,q).w!=receiver_key||
                uint(receiver(uint2(q),1u).x)!=pane)continue;
            float value=ti_luma(sane(TI_LOAD(hdr,q).rgb));
            supported=true;
            lo=min(lo,value);
            hi=max(hi,value);
        }
    }
    if(!supported)return color;
    float luminance=ti_luma(color);
    float clipped=clamp(luminance,lo,hi);
    return luminance>1.e-8?color*(clipped/luminance):center;
}
#endif
void finish_display(uint2 p){
    float3 color=sane(TI_LOAD(hy_upscaled,p).rgb);
#if VALIDATE_MIRROR_HISTORY
    // Keep current radiance at a mirror disocclusion. DLAA can still
    // retain history around a pixel even with an invalid motion vector.
    if(TI_LOAD(display_motion,p).w<0)color=sane(TI_LOAD(hdr,p).rgb);
#endif
#if TRANSMISSION_BIAS
    float2 optical=TI_LOAD(display_motion,p).zw;
    float bias=optical.x;
    if(optical.y>0&&bias<1)color=validate_optical_history_h(p,color);
    if(bias>0){
        // Resolve current coverage at the discontinuity so a single
        // motion vector cannot displace the edge or expose its point sample.
        color=lerp(color,resolve_coverage_h(p),bias);
    }
#endif
    dst[p]=float4(color,1);
}
#else
uint2 src_pixel(int2 q){return uint2(clamp(q,0,int2(SIZE)-1));}
float3 history_fetch(float2 xy){
    float2 g=xy-.5;
    int2 lo=int2(floor(g));
    float2 f=frac(g);
    int2 limit=int2(FINAL_SIZE)-1;
    int2 a=clamp(lo,0,limit),b=clamp(lo+1,0,limit);
    float3 r0=lerp(TI_LOAD(previous_hdr,a).rgb,TI_LOAD(previous_hdr,int2(b.x,a.y)).rgb,f.x);
    float3 r1=lerp(TI_LOAD(previous_hdr,int2(a.x,b.y)).rgb,TI_LOAD(previous_hdr,b).rgb,f.x);
    return lerp(r0,r1,f.y);
}
void tsr(uint2 p){
    float2 scale=float2(SIZE)/float2(FINAL_SIZE);
    float2 center=(float2(p)+.5)*scale;
    float2 at=center+AA_OFFSETS.xy;
    uint2 sample_pos=src_pixel(int2(floor(at)));
    float2 shift=motion_h(sample_pos);
    float2 previous=(center+shift)/scale;
    float4 a=tag_h(sample_pos);
    float3 lo=INF_H,hi=0;
    float4 total=0;
    float4 support=0;
    bool mixed=false;
    [unroll]for(int y=-1;y<=1;++y){
        [unroll]for(int x=-1;x<=1;++x){
            uint2 q=src_pixel(int2(sample_pos)+int2(x,y));
            float2 offset=at-(float2(q)+.5);
            float2 tent=saturate(1-abs(offset));
            float3 value=TI_LOAD(hdr,q).rgb;
            supported=true;
            lo=min(lo,value);
            hi=max(hi,value);
            total+=float4(value,1)*(tent.x*tent.y);
            float4 b=tag_h(q);
            bool common=a.w==b.w || (a.w*b.w>0&&abs(a.w-b.w)<pixel_width(a.w)*2);
            mixed=mixed||!common;
            if(common)support+=float4(value,1);
        }
    }
    float3 color=total.rgb/max(1.e-8,total.w);
    bool prior=settings.options.z!=0&&all(previous>0)&&all(previous<float2(FINAL_SIZE));
    if(prior){
        uint2 q=src_pixel(int2(floor(previous*scale+AA_OFFSETS.zw)));
        float4 old=surface_tag(old_g,q);
        float3 history=history_fetch(previous);
        float depth=project_h(float4(position_h(sample_pos).xyz,1),16u).w;
        bool same=(old.w==0&&a.w==0)||(old.w*a.w>0&&dot(a.xyz,old.xyz)>.9&&abs(depth-old.w)<max(pixel_width(a.w)*2,a.w*.01));
        // Preserve subpixel coverage on stationary silhouettes. An entirely
        // uniform neighborhood with a new radiance discards stale illumination.
        bool static_edge=dot(shift,shift)<.25 && (mixed||!same);
        if(same||static_edge){
            if(!static_edge)history=clamp(history,lo,hi);
            float alpha=rcp(min(float(FRAME_NO)+1.,32.));
            color=lerp(history,color,max(alpha,saturate(length(shift)*.125)));
        }
    }else if(!mixed&&LAMPS.x>LAMPS.y && DIRECT_CFG.x==1){
        color=support.rgb/max(1.,support.w);
    }
    dst[p]=float4(sane(color),1);
}
#endif
