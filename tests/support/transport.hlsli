// Analytic domain. The top plane contains a normal and depth. Override
// the high bits of the endpoint id to exercise lossless sparse keys.
TiCandidate ti_propose(TiConfig c,TI_IMAGE image,uint2 p,float4 entry,uint draw){
    TiCandidate x=ti_discrete(entry);
    x.key|=0xfabc0000u;
    x.proxy=1.0f+float(x.key&3u);
#ifdef TEST_SURVIVAL
    x.survival=(x.key&1u)==0u?0.25f:0.75f;
#endif
    return x;
}
TiReplay ti_trace(TiConfig c,TI_IMAGE image,uint2 p,uint key,uint depth,float3 u,float4 prior_state){
    TiReplay result;
    result.state=prior_state+float4(u,1);
    result.alive=TI_LOAD(image,p+uint2(0,3u*c.region.y)).w>0.0f;
    return result;
}
TiPath ti_evaluate(TiConfig c,TI_IMAGE image,uint2 p,uint key,uint prefix,float4 state){
    uint k=key&3u;
    uint len=c.options.y==0u?1u:(c.options.y==1u?2u:k+1u);
    float4 payload=TI_LOAD(image,p+uint2(0,3u*c.region.y));
    float3 rgb=payload.xyz*(0.25f+float(k)*0.25f);
    if(prefix!=0u){
        float3 check=float3(0,0,0);
        for(uint j=0u;j<prefix;j++)check+=ti_variates(c,key,j);
        if(any(abs(check-state.xyz)>0.0001f)||float(prefix)!=state.w)rgb=float3(100,100,100);
    }
    TiPath v=ti_path(rgb,1.0f,16u+k,true,len);
    for(uint i=0u;i<len;i++){
        float roughness=i+1u==len?0.6f:0.0f;
        v=ti_edge(v,c,i,float4(1,1,1,1),float4(1,1,roughness,0.6f),false,1.0f);
    }
    return v;
}
