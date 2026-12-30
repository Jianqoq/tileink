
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
void deposit_h(float3 x,uint lod,float3 d,float4 ray,uint weight){
    float interval=RC_METRIC.z*cell_width(lod,0u);
    uint id=find_h(locate_cell(x,lod,0u),lod,0u);
    [loop]for(uint level=0;level<RC_COUNT&&id!=NO_PROBE;++level){
        uint parent=frame_grid.Load(descriptor_at(level,id)+4u);
        uint off=bin_at(level,id,quantize_h(d,level));
        uint unused;
        frame_grid.InterlockedAdd(off+12u,weight,unused);
        // H26. A clear interval needs a live parent to supply its far
        // field. At a capacity boundary, close the interval here with
        // the full traced result. A miss still counts as a zero sample.
        if(ray.w<=interval||parent==NO_PROBE){
            atomic_radiance(off,ray.x*weight);
            atomic_radiance(off+4u,ray.y*weight);
            atomic_radiance(off+8u,ray.z*weight);
            break;
        }
        frame_grid.InterlockedAdd(off+16u,weight,unused);
        interval*=4;
        id=parent;
    }
}
void scatter_sample(uint2 p){
    float4 ray=TI_LOAD(samples,p);
    if(ray.w==0)return;
    uint weight=ray.w<0?DENSE_PROBE_STRIDE:1u;
    ray.w=abs(ray.w);
    float3 x=position_h(p).xyz;
    float3 d=direction_h(p,tag_h(p).xyz);
    ScaleH scale=scales_h(x,geom_h(p));
    deposit_h(x,scale.lod,d,ray,weight);
    if(scale.blend>0)deposit_h(x,scale.lod+1u,d,ray,weight);
}
