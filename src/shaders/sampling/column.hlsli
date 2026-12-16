    if(p.y!=0u || p.x>=settings.region.y)return;
    uint stride=settings.options.x;
    float4 v=TI_LOAD(weights,stride==0u?uint2(settings.region.x-1u,p.x):p);
    if(stride!=0u && p.x>=stride){
        float4 prev=TI_LOAD(weights,p-uint2(stride,0));
        v.y+=prev.y;
        v.w=max(v.w,prev.w);
    }
    TI_STORE(p,v);
}
