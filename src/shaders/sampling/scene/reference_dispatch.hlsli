if(any(p>=settings.region.xy))return;
uint first=settings.options.w,count=settings.features.x;
float4 sum=0;
if(first!=0u)sum=TI_LOAD(previous,p);
[loop]for(uint i=0;i<count;i++){
    bool valid;
    float3 sample_rgb=ti_reference(p,first+i,valid);
    if(valid && all(isfinite(sample_rgb)))sum+=float4(sample_rgb,1);
}
if(first+count==settings.features.z)sum/=float(settings.features.z);
TI_STORE(p,sum);
}
