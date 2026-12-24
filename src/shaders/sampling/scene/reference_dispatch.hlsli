#if TI_LOCAL
p.y+=asuint(settings.gates.z);
#endif
#if TI_FRAME_CACHE
// Evaluate cell ownership in absolute screen coordinates in every band.
if(!ti_frame_pixel(p))return;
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
#if (TI_LOCAL_SINGLE && !TI_LOCAL_LOOP) || (TI_STANDALONE)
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
);
#endif
if(pending)return;
float4 result=valid&&all(isfinite(sample_rgb))?float4(sample_rgb,1):0;
TI_STORE(p,result);
#else
#if TI_FILTERED_PATH
const uint first=0,count=1,budget=1,limit=1;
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
uint stride=16u*(1u+2u*TI_SIGNALS);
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
#if TI_COMPACT
if(tail){
    sum=asfloat(next_queue.Load4(offset));
#if TI_SIGNALS
    diffuse=asfloat(next_queue.Load4(offset+16));
    gloss=asfloat(next_queue.Load4(offset+32));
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
    );
#endif
#if TI_SIGNALS && TI_FILM_SINGLE && !TI_LOCAL_RESUME
    if(first==0u){
        feedback_out[p+2u*step_y]=float4(g.normal,g.roughness);
        feedback_out[p+3u*step_y]=float4(g.albedo,g.motion.x);
        feedback_out[p+4u*step_y]=float4(g.f0,g.specular_distance);
        feedback_out[p+5u*step_y]=float4(g.emission,g.motion.y);
    }
#endif
#if TI_LOCAL
    if(pending)return;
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
        {
        float3 spec=max(0,sample_rgb-g.diffuse-g.emission);
        float2 weights=float2(ti_luma(g.diffuse),ti_luma(spec));
        diffuse+=weight*float4(g.diffuse,weights.x*g.distance);
        gloss+=weight*float4(spec,weights.y*g.distance);
        }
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
    diffuse.rgb/=float(budget);
    gloss.rgb/=float(budget);
}
feedback_out[p]=diffuse;
feedback_out[p+step_y]=gloss;
#endif
TI_STORE(p,sum);
#endif
}
