#if TI_LOCAL
p.y+=asuint(settings.gates.z);
#endif
#if TI_SPARSE_LIGHTING && !TI_LOCAL_RESUME && !TI_PREPARE_GUIDES
#if TI_REUSE_GUIDES
if(!ti_lighting_tile(p,lane))return;
#else
p=ti_lighting_pixel(p);
#endif
#endif
#if TI_FRAME_CACHE && !TI_LOCAL_RESUME && (TI_FRAME_SEED || !TI_SHARC)
// The SHaRC update does not own any output pixel. Only standalone ORCA
// assigns its seed paths to a disjoint subset of the camera image.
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
#else
if(any(p>=settings.region.xy))return;
#endif
#if TI_PIXEL_PROBE && !TI_LOCAL_RESUME
// Dedicated 1x1 Reference replay. The continuation appends to its prefix. Clear unwritten events, including the
// primary-miss case, without adding a clear pass to any other variant.
[loop]for(uint row=0;row<35u;++row){
    [unroll]for(uint col=0;col<7u;++col)path_layers[uint2(col,row)]=0;
}
#endif
#if TI_NRC && !TI_LOCAL_RESUME && !TI_PREPARE_GUIDES
nrc_records[p]=0;
#endif
#if TI_ORCA_RECONSTRUCT && TI_PREPARE_GUIDES
// This lane of the NEE scratch record is unused until queue handover.
nee_output.Store(ti_at_pixel(p)+20u,0u);
#endif
// Only the owner of the completed pixel writes its result.
#if (TI_SHARC && TI_FRAME_SEED) || TI_MULTI_GUIDES || (TI_LOCAL_SINGLE && !TI_LOCAL_LOOP) || TI_STANDALONE
#if TI_LAYERS && !TI_LOCAL_RESUME
ti_layer_begin(p);
#endif
bool valid,pending;
TiSignals g;
// Non-hit resume programs share the RR output layout with sample zero.
// Keep their uniform index live so those bindings survive compilation.
#if TI_GUIDE_PAIR && TI_HIT_QUEUE
const uint sampleIndex=1u;
#elif TI_MULTI_GUIDES
uint sampleIndex=settings.options.w;
#else
const uint sampleIndex=0u;
#endif
float3 sample_rgb=ti_reference(p,sampleIndex,valid,g,pending
#if TI_LOCAL_RESUME
    ,local_address
#endif
);
#if TI_SHARC && TI_FRAME_SEED
// Only the cache owns this result. The camera still needs the encoded
// hit or medium stack in dst, including on a sky miss or invalid sample.
return;
#elif TI_PREPARE_GUIDES
// A valid path already stored its hit, stack or sky marker.
if(!valid)TI_STORE(p,float4(0,0,0,0));
#if TI_SPARSE_LIGHTING
// Inactive pixels use this slot for their final emission (including
// unlit materials and the sky). The lighting pass skips their slots.
else if(!ti_has_lighting(p))TI_STORE(p,all(isfinite(sample_rgb))?float4(sample_rgb,1):0);
#endif
#else
if(pending)return;
float4 result=valid&&all(isfinite(sample_rgb))?float4(sample_rgb,1):0;
#if TI_LAYERS
ti_layer_end(p,sampleIndex,result,g);
#endif
#if TI_MULTI_GUIDES
// This sample's target held the camera hit. Its predecessor is the
// ping-pong image, never the target that was used as camera scratch.
if(sampleIndex!=0u)result+=TI_LOAD(previous,p);
if(sampleIndex+1u==settings.features.z)result/=float(settings.features.z);
#endif
#if TI_PIXEL_PROBE
path_layers[uint2(0,0)]=result;
#endif
TI_STORE(p,result);
#endif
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
uint branch=0;
#if TI_FILM_SINGLE
{
    const uint i=0;
#else
[loop]for(uint i=0;i<count && first+i<budget;){
#endif
    bool valid,pending;
    TiSignals g;
#if TI_LAYERS && !TI_LOCAL_RESUME
    ti_layer_begin(p);
#endif
    float3 sample_rgb=ti_reference(p,(first+i)|(branch<<30u),valid,g,pending
#if TI_LOCAL_RESUME
        ,local_address
#endif
    );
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
#if TI_VARIANCE
    // Count only the first branch of the pilot sample, including resumed paths.
    if(first==0u && branch==0u && i==0u)
        cost_out[p]=float4(max(1,g.segments),valid && all(isfinite(sample_rgb))?sample_rgb:0);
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
        && i==0u
    ){
        feedback_out[p+2u*step_y]=float4(g.normal,g.roughness);
        feedback_out[p+3u*step_y]=float4(g.albedo,g.motion.x);
        feedback_out[p+4u*step_y]=float4(g.f0,g.specular_distance);
        feedback_out[p+5u*step_y]=float4(g.emission,g.motion.y);
    }
#endif
#endif
#if TI_LAYERS
    ti_layer_end(p,first+i,valid && all(isfinite(sample_rgb))?float4(sample_rgb,1):0,g);
#endif
    if(valid && all(isfinite(sample_rgb)))sum+=weight*float4(sample_rgb,1);
#if !TI_FILM_SINGLE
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
#if TI_PIXEL_PROBE
path_layers[uint2(0,0)]=sum;
#endif
TI_STORE(p,sum);
#endif
}
