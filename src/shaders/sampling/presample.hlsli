TiConfig c=settings;
    if(any(p>=c.region.xy))return;
    if(TI_LOAD(validity,uint2(0,0)).w<=0.0f){TI_STORE(p,float4(0,0,0,-1));return;}
    TiAddress addr=ti_address(c.options.x,p.yx,c.region.w,0u,3u,0u,1u,0u);
    uint3 bits=ti_words(addr,0u,false);
    float2 u=ti_to_unit(bits).xy;
    uint w=c.options.z,h=c.options.w;
    uint key=0u;
    float4 value;
    if(c.options.y==3u){
        uint depth=c.layout_info.x;
        uint k=(bits.x>>16u)>>(16u-depth);
        uint pitch=c.layout_info.y;
        float4 rect=TI_LOAD(table_data,uint2(k%pitch,k/pitch));
        uint word=bits.x<<depth;
        float2 uv=float2(ti_unit(word),ti_unit(ti_pascal(word)));
        float2 extent=rect.zw-rect.xy;
        float2 upper=float2(TI_FLOAT(TI_BITCAST(rect.z)-1u),TI_FLOAT(TI_BITCAST(rect.w)-1u));
        float pdf=1.0f/(float(1u<<depth)*extent.x*extent.y);
        value=rect.w>0.0f?float4(min(rect.xy+uv*extent,upper),pdf,1):float4(0,0,0,-1);
    }else{
        if(c.options.y==2u){
            uint i=uint(u.x*float(w));
            float4 item=TI_LOAD(table_data,uint2(i,0));
            key=u.y<item.x?i:uint(item.y);
        }else{
            uint lo=0u,hi=h;
            while(lo<hi){
                uint m=(lo+hi)>>1u;
                if(TI_LOAD(table_data,uint2(w-1u,m)).y<=u.y)lo=m+1u;else hi=m;
            }
            uint y=min(lo,h-1u);
            lo=0u;hi=w;
            while(lo<hi){
                uint m=(lo+hi)>>1u;
                if(TI_LOAD(table_data,uint2(m,y)).x<=u.x)lo=m+1u;else hi=m;
            }
            key=min(lo,w-1u)+w*y;
        }
        float4 item=TI_LOAD(table_data,uint2(key%w,key/w));
        value=item.w>0.0f&&item.z>0.0f?float4(float(key&65535u),float(key>>16u),item.z,1):float4(0,0,0,-1);
    }
    TI_STORE(p,value);
}
