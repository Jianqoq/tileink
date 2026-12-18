#if TI_LOCAL
p.y+=asuint(settings.gates.z);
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
#else
if(any(p>=settings.region.xy))return;
#endif
// Only the owner of the completed pixel writes its result.
#if (TI_LOCAL_SINGLE && !TI_LOCAL_LOOP) || (TI_STANDALONE && !(TI_DEFERRED && TI_LOCAL))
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
if(pending)return;
float4 result=valid&&all(isfinite(sample_rgb))?float4(sample_rgb,1):0;
TI_STORE(p,result);
#else
uint first=settings.options.w,count=settings.features.x;
uint budget=ti_budget(p);
uint limit=settings.features.z+(settings.features.w==2u?min(settings.features.z/2u,max(1u,settings.features.z/4u)):0u);
#if TI_COMPACT
// One winner at most per horizontal pair. The indirect pass resumes
// from the exact accumulated value, with no reordering of float sums.
uint stride=16u*(1u+2u*TI_SIGNALS+TI_CACHE);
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
#if TI_CACHE
float4 training=0;
if(first!=0u && !tail)training=TI_LOAD(prior_signals,p+6u*step_y);
#endif
if(first!=0u && !tail){
    // Alternating output textures must retain the first path's stable guides.
    [unroll]for(uint plane=2;plane<=5;plane++)
        feedback_out[p+plane*step_y]=TI_LOAD(prior_signals,p+plane*step_y);
    diffuse=TI_LOAD(prior_signals,p);
    gloss=TI_LOAD(prior_signals,p+step_y);
}
#endif
#if TI_COMPACT
if(tail){
    sum=asfloat(next_queue.Load4(offset));
#if TI_SIGNALS
    diffuse=asfloat(next_queue.Load4(offset+16));
    gloss=asfloat(next_queue.Load4(offset+32));
#if TI_CACHE
    training=asfloat(next_queue.Load4(offset+48));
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
[loop]for(uint i=0;i<count && first+i<budget;){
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
    float weight=g.split?rcp(float(passes)):1.0f;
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
        float3 spec=max(0,sample_rgb-g.diffuse-g.emission);
        float2 weights=float2(ti_luma(g.diffuse),ti_luma(spec));
        diffuse+=weight*float4(g.diffuse,weights.x*g.distance);
        gloss+=weight*float4(spec,weights.y*g.distance);
#if TI_CACHE
        training+=weight*g.training;
#endif
    }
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
    if(valid && all(isfinite(sample_rgb)))sum+=weight*float4(sample_rgb,1);
#if !TI_WAVEFRONT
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
#if TI_CACHE
    next_queue.Store4(offset+48,asuint(training));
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
    diffuse.rgb/=float(budget);
    gloss.rgb/=float(budget);
}
feedback_out[p]=diffuse;
feedback_out[p+step_y]=gloss;
#if TI_CACHE
if(first+count==limit)training.rgb/=max(1,training.w);
feedback_out[p+6u*step_y]=training;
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
