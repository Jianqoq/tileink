if(any(p>=settings.region.xy))return;
#ifdef TI_DIRTY_ROWS
    if(TI_LOAD(changed_rows,uint2(0,p.y)).x==0.0f)return;
#endif
    uint stride=settings.options.x;
    float4 v=TI_LOAD(weights,p);
    if(stride==0u){
        float value=v.x;
        v=float4(value,value,value,value>=0.0f&&isfinite(value)?0.0f:1.0f);
    }else if(settings.options.y==0u&&p.x>=stride){
        float4 prev=TI_LOAD(weights,p-uint2(stride,0));
        v.xy+=prev.xy;
        v.w=max(v.w,prev.w);
    }else if(settings.options.y==1u&&p.y>=stride){
        float4 prev=TI_LOAD(weights,p-uint2(0,stride));
        v.y+=prev.y;
        v.w=max(v.w,prev.w);
    }
    TI_STORE(p,v);
}
