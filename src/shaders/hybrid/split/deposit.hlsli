
// Floating-point atomic addition is optional in both APIs. A 32-bit
// compare/exchange is sufficient here. Each lane makes independent progress.
void atomic_radiance(uint off,float light){
    if(light<=0)return;
    uint old=frame_grid.Load(off);
    [allow_uav_condition][loop]for(;;){
        uint next=asuint(asfloat(old)+light);
        uint observed;
        frame_grid.InterlockedCompareExchange(off,old,next,observed);
        if(observed==old)break;
        old=observed;
    }
}
// Freeman et al. §5 [H1,H9] and Tollenaar's interval diagrams [H13].
// The numerator receives radiance at the first hit only. Empty intervals
// carry unit transmittance. No observations are invented behind the hit.
void deposit_h(float3 x,uint lod,float3 d,float4 ray){
    float interval=RC_METRIC.z*cell_width(lod,0u);
    [loop]for(uint level=0;level<RC_COUNT;++level){
        uint id=find_h(locate_cell(x,lod,level),lod,level);
        if(id==NO_PROBE)break;
        uint off=bin_at(level,id,quantize_h(d,level));
        uint unused;
        frame_grid.InterlockedAdd(off+12u,1u,unused);
        if(ray.w<=interval||level+1u==RC_COUNT){
            atomic_radiance(off,ray.x);
            atomic_radiance(off+4u,ray.y);
            atomic_radiance(off+8u,ray.z);
            break;
        }
        frame_grid.InterlockedAdd(off+16u,1u,unused);
        interval*=4;
    }
}
void scatter_sample(uint2 p){
    float4 ray=TI_LOAD(samples,p);
    if(ray.w<=0)return;
    float3 x=position_h(p).xyz;
    float3 d=direction_h(p,tag_h(p).xyz);
    ScaleH scale=scales_h(x);
    deposit_h(x,scale.lod,d,ray);
    if(scale.blend>0)deposit_h(x,scale.lod+1u,d,ray);
}
