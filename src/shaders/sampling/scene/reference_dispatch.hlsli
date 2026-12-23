#if TI_DENSE_RR_COMPUTE && !defined(__spirv__)
// Visit adjacent columns of 16 workgroups for traversal locality. Permute
// whole 8x8 groups before bounds checks so padding moves with the edge pixels.
// The final short band keeps its original row order.
{
    uint2 groups=(settings.region.xy+7u)>>3u;
    uint2 group=p>>3u;
    uint band=group.y&~15u;
    if(band+16u<=groups.y){
        uint index=(group.y&15u)*groups.x+group.x;
        p=(uint2(index>>4u,band+(index&15u))<<3u)+(p&7u);
    }
}
#endif
#if TI_LOCAL
p.y+=asuint(settings.gates.z);
#endif
#if TI_FRAME_CACHE
// Evaluate cell ownership in absolute screen coordinates in every band.
if(!ti_frame_pixel(p))return;
#endif
#if TI_CLUSTERED && TI_LOCAL_RESUME
// Only bounce zero consumes the mask. Compacted lanes no longer share
// a raster workgroup and must not enter a cluster barrier.
uint2 cluster=0;
#elif TI_CLUSTERED
// Synchronize the full workgroup before discarding the edge lanes.
uint2 cluster=ti_cluster(p,lane);
#endif
#if TI_SPATIAL
float4 gi=0,reflection=0,transmission=0;
#endif
#if !TI_COMPACT || TI_LOCAL_RESUME
const bool tail=false;
#endif
#if TI_LOCAL_RESUME
uint local_address;
if(!ti_local_pop(p,lane,local_address))return;
#elif TI_COMPACT
bool tail=(settings.features.x>>31)!=0u;
if(tail){if(!ti_pop(p,lane))return;}
else if(any(p>=settings.region.xy))return;
#elif TI_WAVEFRONT
if(settings.features.x>0){
    if(!ti_pop(p,lane))return;
}else if(any(p>=settings.region.xy))return;
#elif TI_RESTIR_PT
// One candidate path per pixel. Edge lanes publish an empty reservoir
// through the same barriers before leaving the workgroup.
uint2 pt_pair=0;
#if TI_PT_SPATIAL
pt_pair=ti_pt_pair(p,settings.region.xy,settings.region.w,settings.options.x);
#endif
bool pt_valid=false,pt_pending=false;
TiSignals pt_signals=(TiSignals)0;
float3 pt_sample=0;
if(all(p<settings.region.xy))pt_sample=ti_reference(p,0u,pt_valid,pt_signals,pt_pending);
pt_sample=ti_pt_exchange(p,pt_signals,pt_sample,pt_valid,pt_pair);
if(any(p>=settings.region.xy))return;
#else
if(any(p>=settings.region.xy))return;
#endif
// Only the owner of the completed pixel writes its result.
#if (TI_LOCAL_SINGLE && !TI_LOCAL_LOOP) || (TI_STANDALONE && !(TI_DEFERRED && TI_LOCAL))
#if TI_RESTIR_PT
bool valid=pt_valid,pending=false;
float3 sample_rgb=pt_sample;
#else
bool valid,pending;
TiSignals g;
float3 sample_rgb=ti_reference(p,0u,valid,g,pending
#if TI_LOCAL_RESUME
    ,local_address
#endif
#if TI_CLUSTERED
    ,cluster
#endif
);
#endif
if(pending)return;
float4 result=valid&&all(isfinite(sample_rgb))?float4(sample_rgb,1):0;
TI_STORE(p,result);
#else
#if TI_FILTER_OUTPUT || TI_FILTERED_PATH
const uint first=0,count=1,budget=1,limit=1;
#if TI_RR_OUTPUT
float4 rr_target=0;
#endif
#if TI_NRD_OUTPUT
float4 filter_surface=0;
float filter_distance=0,filter_z=0;
#endif
#elif TI_FILM_SINGLE
uint first=settings.options.w,count=1u;
uint budget=settings.features.z;
uint limit=budget;
#else
uint first=settings.options.w,count=settings.features.x;
uint budget=ti_budget(p);
uint limit=settings.features.z+(settings.features.w==2u?min(settings.features.z/2u,max(1u,settings.features.z/4u)):0u);
#endif
#if TI_COMPACT
// One winner at most per horizontal pair. The indirect pass resumes
// from the exact accumulated value, with no reordering of float sums.
#if TI_COVERAGE
uint stride=64u;
#else
uint stride=16u*(1u+2u*TI_SIGNALS);
#endif
uint offset=16+4*settings.region.x*settings.region.y+
    stride*ti_tail_slot(p,settings.region.x);
count&=0x7fffffffu;
if(tail){first=settings.features.z;count=limit-first;}
else limit=settings.features.z;
#endif
uint passes=1u+TI_RAW(5).w;
#if TI_WAVEFRONT
uint branch=first%passes;
uint sample_index=first/passes;
limit*=passes;
count=1;
TiSignals g;
bool valid,pending;
float3 sample_rgb=0;
if(sample_index<budget){
    sample_rgb=ti_reference(p,sample_index|(branch<<30u),valid,g,pending);
    if(pending)return;
}
#endif
float4 sum=0;
#if TI_SIGNALS
uint2 step_y=uint2(0,settings.region.y);
float4 diffuse=0,gloss=0;
#if TI_COVERAGE
// Premultiplied radiance from non-guide surfaces, plus the number of
// samples belonging to the guide. Keep both across chunks and queues.
float4 layer=0;
#if TI_FILM_SINGLE
if(first!=0u)layer=feedback_out[p+6u*step_y];
#else
if(first!=0u && !tail)layer=TI_LOAD(prior_signals,p+6u*step_y);
#endif
#endif
// The distance-only layout has one sample and always starts at zero.
#if !TI_FILTER_OUTPUT
if(first!=0u && !tail){
#if TI_FILM_SINGLE
    diffuse=feedback_out[p];
    gloss=feedback_out[p+step_y];
#else
    // Alternating output textures must retain the first path's stable guides.
    [unroll]for(uint plane=2;plane<=5;plane++)
        feedback_out[p+plane*step_y]=TI_LOAD(prior_signals,p+plane*step_y);
    diffuse=TI_LOAD(prior_signals,p);
    gloss=TI_LOAD(prior_signals,p+step_y);
#endif
}
#endif
#endif
#if TI_COMPACT
if(tail){
    sum=asfloat(next_queue.Load4(offset));
#if TI_SIGNALS
    diffuse=asfloat(next_queue.Load4(offset+16));
    gloss=asfloat(next_queue.Load4(offset+32));
#if TI_COVERAGE
    layer=asfloat(next_queue.Load4(offset+48));
#endif
#endif
}else
#endif
if(first!=0u)sum=TI_LOAD(previous,p);
#if TI_WAVEFRONT
if(sample_index<budget && (branch==0u || g.split)){
    float weight=g.split?rcp(float(passes)):1.0f;
#else
uint branch=0;
#if TI_FILM_SINGLE
{
    const uint i=0;
#else
[loop]for(uint i=0;i<count && first+i<budget;){
#endif
#if TI_RESTIR_PT
    bool valid=pt_valid,pending=false;
    TiSignals g=pt_signals;
    float3 sample_rgb=pt_sample;
#else
    bool valid,pending;
    TiSignals g;
    float3 sample_rgb=ti_reference(p,(first+i)|(branch<<30u),valid,g,pending
#if TI_LOCAL_RESUME
        ,local_address
#endif
#if TI_CLUSTERED
        ,cluster
#endif
    );
#endif
#if TI_FILM_SINGLE && !TI_LOCAL_RESUME
#if TI_FILTER_OUTPUT
#if TI_EARLY_RR_GUIDES
    // IDs and motion have already been published. Without daylight
    // separation the final radiance encoder only needs optical distance.
    rr_target.w=g.optical_target.w;
#else
    ti_filter_primary(p,g);
#if TI_RR_OUTPUT
    rr_target=g.optical_target;
#endif
#endif
#if TI_NRD_OUTPUT
    filter_surface=float4(g.albedo,g.roughness);
    filter_distance=g.specular_distance;
    filter_z=g.screen.z;
#if TI_LOCAL
    // A pending pixel has no radiance yet. Use its own output slot for
    // the unrounded albedo and roughness until the matching lane resumes.
    if(pending){
        TI_STORE(p,filter_surface);
        // This band drains before the next producer reuses the same rows.
        feedback_out[p-uint2(0,asuint(settings.gates.z))]=float4(filter_z,filter_distance,0,0);
    }
#endif
#endif
#elif TI_SHARED_GUIDES
    // Convert once at the SDK boundary, using the same typed stores as prepare.
    float3 n=dot(g.normal,g.normal)>0?normalize(g.normal):float3(0,0,1);
    surface_nr[p]=float4(n,g.roughness);
    surface_base[p]=float4(g.albedo,0);
    surface_f0[p]=float4(g.f0,0);
#elif TI_DISTANCE_GUIDES
    // The first hit owns these values even if Local resumes in a later dispatch.
    feedback_out[p+step_y]=float4(g.normal,g.roughness);
    feedback_out[p+2u*step_y]=float4(g.albedo,0);
    feedback_out[p+3u*step_y]=float4(g.f0,g.specular_distance);
#else
    if(first==0u){
        feedback_out[p+2u*step_y]=float4(g.normal,g.roughness);
        feedback_out[p+3u*step_y]=float4(g.albedo,g.motion.x);
        feedback_out[p+4u*step_y]=float4(g.f0,g.specular_distance);
        feedback_out[p+5u*step_y]=float4(g.emission,g.motion.y);
    }
#endif
#endif
#if TI_LOCAL
    if(pending)return;
#endif
#if TI_SPATIAL
    valid=valid && all(isfinite(g.gi)) && all(isfinite(g.reflection)) && all(isfinite(g.transmission));
    if(valid && all(isfinite(sample_rgb))){
        gi+=float4(g.gi,ti_luma(g.albedo));
        reflection+=float4(g.reflection,g.roughness);
        transmission+=float4(g.transmission,g.glass);
    }
#endif
#if TI_FILTERED_PATH
    const float weight=1.0f;
#else
    float weight=g.split?rcp(float(passes)):1.0f;
#endif
#endif
#if TI_VARIANCE
    // Use the same pilot path across schedules, even when split or resumed.
    if(first==0u && branch==0u
#if !TI_WAVEFRONT
        && i==0u
#endif
    )cost_out[p]=float4(max(1,g.segments),valid && all(isfinite(sample_rgb))?sample_rgb:0);
#endif
#if TI_SIGNALS
    if(valid && all(isfinite(sample_rgb))){
#if TI_COVERAGE
        // The magnitude is the guide weight. A negative weight marks
        // visibility-only samples (sky, emission, unlit surfaces). Once
        // any path has scattered light the sign stays positive, including
        // across chunk and queue boundaries. Sample zero owns the guide.
        bool visible_only=layer.w<=0 && all(sample_rgb==g.emission);
        layer.w=abs(layer.w);
        if(g.other_surface)layer.rgb+=weight*sample_rgb;
        else
#endif
        {
#if TI_COVERAGE
        layer.w+=weight;
#endif
        float3 spec=max(0,sample_rgb-g.diffuse-g.emission);
        float2 weights=float2(ti_luma(g.diffuse),ti_luma(spec));
        diffuse+=weight*float4(g.diffuse,weights.x*g.distance);
        gloss+=weight*float4(spec,weights.y*g.distance);
        }
#if TI_COVERAGE
        if(visible_only)layer.w=-layer.w;
#endif
    }
#if !TI_FILM_SINGLE
    if(first==0u && branch==0u
#if !TI_WAVEFRONT
        && i==0u
#endif
    ){
        feedback_out[p+2u*step_y]=float4(g.normal,g.roughness);
        feedback_out[p+3u*step_y]=float4(g.albedo,g.motion.x);
        feedback_out[p+4u*step_y]=float4(g.f0,g.specular_distance);
        feedback_out[p+5u*step_y]=float4(g.emission,g.motion.y);
    }
#endif
#endif
    if(valid && all(isfinite(sample_rgb)))sum+=weight*float4(sample_rgb,1);
#if !TI_WAVEFRONT && !TI_FILM_SINGLE
    branch=g.split && branch+1u<passes?branch+1u:0u;
    if(branch==0u)i++;
#endif
}
#if TI_COMPACT
if(!tail && first+count==limit && budget>limit){
    next_queue.Store4(offset,asuint(sum));
#if TI_SIGNALS
    next_queue.Store4(offset+16,asuint(diffuse));
    next_queue.Store4(offset+32,asuint(gloss));
#if TI_COVERAGE
    next_queue.Store4(offset+48,asuint(layer));
#endif
#endif
    return;
}
#endif
if(first+count==limit){
    sum/=float(budget);
#if TI_VARIANCE
    ti_learn_variance(p,sum,budget);
#endif
}
#if TI_SIGNALS
if(first+count==limit){
    diffuse.w/=max(ti_luma(diffuse.rgb),1e-20f);
    gloss.w/=max(ti_luma(gloss.rgb),1e-20f);
#if TI_COVERAGE
    diffuse.rgb/=max(abs(layer.w),1.0f);
    gloss.rgb/=max(abs(layer.w),1.0f);
    layer/=float(budget);
#else
    diffuse.rgb/=float(budget);
    gloss.rgb/=float(budget);
#endif
}
#if TI_COVERAGE
feedback_out[p+6u*step_y]=layer;
#endif
#if TI_RR_OUTPUT
#if TI_LOCAL_RESUME
rr_target=optical_guides[p];
#endif
ti_filter_rr(p,rr_target,sum,diffuse.w,gloss.w);
#elif TI_NRD_OUTPUT
#if TI_LOCAL_RESUME
filter_surface=dst[p];
float2 distances=feedback_out[p-uint2(0,asuint(settings.gates.z))].xy;
filter_z=distances.x;
filter_distance=distances.y;
#endif
ti_filter_nrd(p,filter_z,sum.w,filter_surface,filter_distance,diffuse,gloss);
#elif TI_DISTANCE_GUIDES
feedback_out[p]=float4(diffuse.w,gloss.w,0,0);
#else
feedback_out[p]=diffuse;
feedback_out[p+step_y]=gloss;
#endif
#endif
#if TI_SPATIAL
uint2 row=uint2(0,settings.region.y);
#if TI_LOCAL
// Each completed sample has exactly one writer. The three-layer UAV is
// also the running sum, in the same order as the dense SPP loop.
if(first!=0u){
    gi+=feedback_out[p];
    reflection+=feedback_out[p+row];
    transmission+=feedback_out[p+2*row];
}
if(first+count!=limit)budget=1u;
#endif
feedback_out[p]=gi/float(budget);
feedback_out[p+row]=reflection/float(budget);
feedback_out[p+2*row]=transmission/float(budget);
#endif
TI_STORE(p,sum);
#endif
}
