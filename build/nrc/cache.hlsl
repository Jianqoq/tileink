// Tileink supplies one receiver and one measured suffix per training path.
// All network weights, query compaction and training stay in the optional SDK.
#define ENABLE_NRC 1
#if UPDATE
#define NRC_UPDATE 1
#else
#define NRC_QUERY 1
#endif
#include "Nrc.hlsli"
#include "../../src/shaders/sampling/scene/nrc_record.hlsli"
Texture2D<float4> records:register(t0);
Texture2D<float4> lighting:register(t1);
#ifdef __spirv__
[[vk::image_format("rgba32f")]]
#endif
RWTexture2D<float4> outputLight:register(u2);
RWStructuredBuffer<NrcPackedQueryPathInfo> queries:register(u3);
RWStructuredBuffer<NrcPackedTrainingPathInfo> training:register(u4);
RWStructuredBuffer<NrcPackedPathVertex> vertices:register(u5);
RWStructuredBuffer<NrcRadianceParams> params:register(u6);
RWStructuredBuffer<uint> counters:register(u7);
#ifdef __spirv__
RWStructuredBuffer<uint> localCounters:register(u8);
[numthreads(1,1,1)]
void publish(){
    const uint key=(uint)NrcCounter::Queries;
    counters[key]=localCounters[key];
}
#endif
struct Config{NrcConstants constants;};
#ifdef __spirv__
[[vk::push_constant]] Config cfg;
#else
ConstantBuffer<Config> cfg:register(b8);
#endif
[numthreads(8,8,1)]
void main(uint2 index:SV_DispatchThreadID){
    NrcConstants c=cfg.constants;
#if UPDATE
    if(any(index>=c.trainingDimensions))return;
    uint2 p=ti_nrc_seed(index,c.frameDimensions,c.pad0);
#else
    if(any(index>=c.frameDimensions))return;
    uint2 p=index;
    outputLight[p]=lighting[p];
#endif
    NrcBuffers b;
    b.queryPathInfo=queries;
    b.trainingPathInfo=training;
    b.trainingPathVertices=vertices;
    b.queryRadianceParams=params;
#ifdef __spirv__
    b.countersData=localCounters;
#else
    b.countersData=counters;
#endif
    NrcContext ctx=NrcCreateContext(c,b,index);
    NrcPathState path=NrcCreatePathState(c,0);
    float4 pos=records[p];
    float3 beta=1,light=0;
    uint2 row=uint2(0,c.frameDimensions.y);
    if(UPDATE ? pos.w<0 : pos.w>0){
        float4 data=records[p+row];
        float4 weight=records[p+2*row];
        NrcSurfaceAttributes a=(NrcSurfaceAttributes)0;
        a.encodedPosition=NrcEncodePosition(pos.xyz,c);
        a.roughness=abs(pos.w);
        a.shadingNormal=ti_nrc_unpack_dir(data.x);
        a.viewVector=ti_nrc_unpack_dir(data.y);
        a.diffuseReflectance=ti_nrc_unpack_rgb(data.z);
        a.specularF0=ti_nrc_unpack_rgb(data.w);
        beta=weight.xyz;
        NrcUpdateOnHit(ctx,path,a,weight.w,0,beta,light);
#if UPDATE
        light=max(0,lighting[p].xyz-records[index+3*row].xyz)/weight.xyz;
        NrcUpdateOnMiss(path);
#endif
    }
    NrcWriteFinalPathInfo(ctx,path,beta,light);
}
