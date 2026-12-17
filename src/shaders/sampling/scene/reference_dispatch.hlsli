if(any(p>=settings.region.xy))return;
uint first=settings.options.w,count=settings.features.x;
uint budget=ti_budget(p);
uint limit=settings.features.z+(settings.features.w==2u?settings.features.z/2u:0u);
float4 sum=0;
#if TI_SIGNALS
uint2 step_y=uint2(0,settings.region.y);
float4 diffuse=0,gloss=0;
#if TI_CACHE
float4 training=0;
if(first!=0u)training=TI_LOAD(prior_signals,p+6u*step_y);
#endif
if(first!=0u){
    // Alternating output textures must retain the first path's stable guides.
    [unroll]for(uint plane=2;plane<=5;plane++)
        feedback_out[p+plane*step_y]=TI_LOAD(prior_signals,p+plane*step_y);
    diffuse=TI_LOAD(prior_signals,p);
    gloss=TI_LOAD(prior_signals,p+step_y);
}
#endif
if(first!=0u)sum=TI_LOAD(previous,p);
bool branch=false;
[loop]for(uint i=0;i<count && first+i<budget;){
    bool valid;
    TiSignals g;
    float3 sample_rgb=ti_reference(p,(first+i)|(branch?0x80000000u:0u),valid,g);
    float weight=branch || g.split?0.5f:1.0f;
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
    if(first+i==0u && !branch){
        feedback_out[p+2u*step_y]=float4(g.normal,g.roughness);
        feedback_out[p+3u*step_y]=float4(g.albedo,0);
        feedback_out[p+4u*step_y]=float4(g.f0,g.specular_distance);
        feedback_out[p+5u*step_y]=float4(g.emission,0);
    }
#endif
    if(valid && all(isfinite(sample_rgb)))sum+=weight*float4(sample_rgb,1);
    branch=!branch && g.split;
    if(!branch)i++;
}
if(first+count==limit)sum/=float(budget);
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
TI_STORE(p,sum);
}
