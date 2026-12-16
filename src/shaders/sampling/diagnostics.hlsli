// Pixel footprints with closed-form integrals. The offset is an integer
// translation, avoiding estimated flow in temporal error measurements.
float ti_signal(uint2 p,uint offset,float2 uv){
    uint x=(p.x-offset)&63u;
    float q=float((13u*x+7u*(p.y&63u))&63u)/64.0f;
    float line_u=TI_FRAC(uv.x+q);
    switch(p.y%5u){
    case 0u:return float((uint(8.0f*uv.x)^uint(8.0f*uv.y)^x)&1u);
    case 1u:return line_u<0.03125f?1.0f:0.0f;
    case 2u:{
        float x2=line_u*line_u;
        float x4=x2*x2;
        float x8=x4*x4;
        float x16=x8*x8;
        return x16*x16;
    }
    case 3u:return uv.x+uv.y<q?1.0f:0.0f;
    default:return line_u<0.125f && uv.y<0.125f?64.0f:0.0f;
    }
}

float4 ti_measure(uint2 p,TiParams cfg TI_STBN_ARG){
    TiAddress a=ti_address(cfg.stream.x,p+cfg.region.zw,cfg.stream.y,cfg.stream.z,
                            cfg.address.x,cfg.address.y,cfg.address.z,cfg.extra.y);
    uint mode=cfg.stream.w;
    if(mode<=1u){
        return float4(ti_draw(a,cfg.address.w,mode==1u TI_STBN_USE),1.0f);
    }
    float sum=0.0f,sum2=0.0f;
    for(uint i=0u;i<cfg.address.w;++i){
        float value=ti_signal(p,cfg.extra.x,ti_draw(a,i,false TI_STBN_USE).xy);
        sum+=value;
        sum2+=value*value;
    }
    float count=float(cfg.address.w);
    float mean=sum/count;
    float variance=max(0.0f,sum2-mean*sum)/max(1.0f,count-1.0f);
    return float4(mean,variance,count,0.0f);
}
