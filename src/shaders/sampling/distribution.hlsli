// Input draws are in [0,1). Table offsets are float indices, not bytes.
#ifdef __METAL_VERSION__
#define TI_TABLE device const float*
#define TI_FETCH(data,i) data[i]
#else
#define TI_TABLE ByteAddressBuffer
#define TI_FETCH(data,i) asfloat(data.Load(4u*(i)))
#endif
float2 ti_polar(float radius,float v){
    float a=6.28318530718f*v;
    return float2(cos(a),sin(a))*radius;
}
// xy and area density
float3 ti_disk(float2 uv){return float3(ti_polar(sqrt(uv.x),uv.y),0.31830988618f);}
// xyz and solid-angle density. Mode follows Direction.
float4 ti_direction(float2 uv,uint mode){
    float z=mode==0u?1.0f-2.0f*uv.x:(mode==1u?uv.x:sqrt(1.0f-uv.x));
    float pdf=(mode==0u?0.25f:(mode==1u?0.5f:z))*0.31830988618f;
    return float4(ti_polar(sqrt(mode==2u?uv.x:max(0.0f,1.0f-z*z)),uv.y),z,pdf);
}
float4 ti_entry(TI_TABLE data,uint k){
    return float4(TI_FETCH(data,k),TI_FETCH(data,k+1u),TI_FETCH(data,k+2u),TI_FETCH(data,k+3u));
}
float2 ti_cdf(TI_TABLE data,uint base,uint count,float u){
    uint lo=0u,hi=count;
    while(lo<hi){
        uint mid=(lo+hi)>>1u;
        if(TI_FETCH(data,base+mid)<=u)lo=mid+1u;
        else hi=mid;
    }
    float start=0.0f;
    if(lo!=0u)start=TI_FETCH(data,base+lo-1u);
    return float2(float(lo),TI_FETCH(data,base+lo)-start);
}
float2 ti_alias(TI_TABLE data,uint base,uint count,float2 uv){
    uint col=uint(uv.x*float(count));
    float4 item=ti_entry(data,base+4u*col);
    if(uv.y<item.x)return float2(float(col),item.z);
    return float2(item.y,TI_FETCH(data,base+4u*uint(item.y)+2u));
}
float3 ti_grid(TI_TABLE data,uint base,uint2 size,float2 uv){
    float2 row=ti_cdf(data,base,size.y,uv.y);
    float2 col=ti_cdf(data,base+size.y+uint(row.x)*size.x,size.x,uv.x);
    return float3(col.x,row.x,col.y*row.y);
}
float3 ti_slice(TI_TABLE data,uint base,uint depth,uint bits){
    uint index=(bits>>16u)>>(16u-depth);
    float4 box=ti_entry(data,base+4u*index);
    uint v=bits<<depth;
    float2 uv=float2(ti_unit(v),ti_unit(ti_pascal(v)));
    float2 extent=box.zw-box.xy;
    float2 upper=float2(TI_FLOAT(TI_BITCAST(box.z)-1u),TI_FLOAT(TI_BITCAST(box.w)-1u));
    return float3(min(box.xy+uv*extent,upper),1.0f/(float(1u<<depth)*extent.x*extent.y));
}
