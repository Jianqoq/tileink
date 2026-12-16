// Each key names one term of the same sum used by the dense benchmark.
// Vary reverse density, endpoint and connection eligibility independently.
TiCandidate ti_propose(TiConfig c,TI_IMAGE image,uint2 p,float4 entry,uint draw){
    return ti_discrete(entry);
}
TiReplay ti_trace(TiConfig c,TI_IMAGE image,uint2 p,uint key,uint depth,float3 u,float4 prior_state){
    TiReplay result;
    result.state=prior_state+float4(u,1);
    result.alive=true;
    return result;
}
TiPath ti_evaluate(TiConfig c,TI_IMAGE image,uint2 p,uint key,uint prefix,float4 state){
    float4 attr=TI_LOAD(image,p+uint2(0,3u*c.region.y));
    float dx=(attr.x-12.0f-13.0f*float(key))/9.0f;
    float dy=(attr.y-7.0f-20.0f*float(key&1u))/11.0f;
    float3 rgb=float3(0.55f+0.15f*float(key),0.8f,1.0f-0.18f*float(key))*(0.02f+0.62f/(1.0f+dx*dx+dy*dy));
    float vis=(key==1u&&attr.z<15.0f)||state.w!=float(prefix)?0.0f:1.0f;
    uint len=key+1u;
    TiPath v=ti_path(rgb,vis,key,true,len);
    uint region=uint(attr.x)/3u+uint(attr.y)/5u;
    for(uint i=0u;i<len;i++){
        bool last=i+1u==len;
        float roughness=(last?(region%3u==0u):(i==0u||key==3u))?0.01f:0.6f;
        float reverse_pdf=region%2u==0u?10000.0f:1.0f;
        v=ti_edge(v,c,i,float4(1,1,1,1),float4(1,reverse_pdf,roughness,0.5f),false,1.0f);
    }
    return v;
}
