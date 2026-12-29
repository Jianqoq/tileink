
// [H15] One reconstruction step. Normalized screen-space motion maps
// current -> previous, excluding the subpixel offsets on both projections.
#if STAGE_prepare_display
void prepare_display(uint2 p){
    float z=tag_h(p).w;
    float2 mv=motion_h(p)/float2(SIZE);
#if VIRTUAL_HIT
    float4 guide=TI_LOAD(virtual_depth,p);
    if(guide.w>0){
        z=guide.x;
        mv=TI_LOAD(virtual_motion,p).xy;
    }
#endif
    float near_z=asfloat(TI_RAW(42).z);
    float far_z=OCC.w;
    float device_z=z<=0?0:saturate((near_z/z)*(far_z-z)/(far_z-near_z));
    hy_motion_out[p]=float4(clamp(mv,-65504.,65504.),0,0);
    hy_depth_out[p]=float4(device_z,0,0,0);
    hy_hdr_out[p]=float4(min(sane(TI_LOAD(hdr,p).xyz),65504.),1);
}
#elif STAGE_finish_display
void finish_display(uint2 p){
    dst[p]=float4(sane(TI_LOAD(hy_upscaled,p).xyz),1);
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
