// Portable interface to the calling transport kernel. The proposal ID
// identifies the path across receivers and is never converted to float.
struct TiCandidate {uint key;float pdf;float proxy;float survival;};
struct TiPath {
    float4 hit;
    float4 sig;
#if TI_GEOMETRY_POOL
    uint2 endpoint;
#endif
};
struct TiReplay {float4 state;bool alive;};

TiCandidate ti_discrete(float4 entry){
    TiCandidate result;
    result.key=uint(entry.x)|(uint(entry.y)<<16u);
    result.pdf=entry.w>0.0f?entry.z:0.0f;
    result.proxy=1.0f;
    result.survival=1.0f;
    return result;
}
TiPath ti_path(float3 rgb,float visibility,uint topology,bool nee,uint length){
    TiPath v;
#if TI_GEOMETRY_POOL
    v.endpoint=0;
#endif
    v.hit=float4(rgb*visibility,1.0f);
    v.sig=float4(float(topology),nee?1.0f:0.0f,float(length),0);
    return v;
}
// Edges arrive in path order. Store only the earliest usable connection.
TiPath ti_edge(TiPath v,TiConfig c,uint i,float4 geometry,float4 pdf,bool diffuse,float area){
    bool last=i+1u==uint(v.sig.z);
    if(c.options.y!=0u&&v.sig.w==0.0f&&ti_connect(c,geometry,pdf,diffuse,area,last,v.sig.y>0.0f)){
        v.sig.w=float(i+1u);
        v.hit.w=geometry.z/geometry.x;
        if(c.options.y!=1u)v.hit.w*=pdf.x*(last?1.0f:geometry.w);
    }
    return v;
}
TiPath ti_checked(TiConfig c,TiPath v,uint key){
    bool valid=v.sig.z>=1.0f&&v.sig.z<=255.0f&&v.sig.w<=v.sig.z&&v.sig.x>=0.0f&&v.sig.x<16777216.0f
        &&all(isfinite(v.hit))&&all(v.hit>=float4(0,0,0,0))&&all(isfinite(v.sig))
        &&(c.options.y!=0u||v.sig.z==1.0f)&&(c.options.y!=1u||v.sig.z>=2.0f);
    if(!valid){v.hit=float4(0,0,0,0);v.sig=v.hit;}
    v.sig.y+=float((key>>16u)*2u);
    return v;
}
uint ti_key(TiPool x){
    return (uint(x.record.x)-1u)|((uint(x.sig.y)>>1u)<<16u);
}
float3 ti_variates(TiConfig c,uint key,uint depth){
    uint2 id=uint2(key,0u);
    return float3(ti_draw(ti_address(c.options.x,id,0u,0u,5u,depth,0u,0u),0u,false).x,
                  ti_draw(ti_address(c.options.x,id,0u,0u,6u,depth,0u,0u),0u,false).xy);
}
TiPool ti_zero(){
    TiPool v;
#if TI_GEOMETRY_POOL
    v.endpoint=0;
#endif
    v.record=float4(0,0,0,0);v.color=v.record;v.sig=v.record;v.hit=v.record;
    return v;
}
