// Regress the primary receiver's diffuse indirect irradiance. The
// unfiltered reference remains separate from all training observations.
Texture2D<float4> visible:register(t0);
Texture2D<float4> signals:register(t1);
#ifdef __spirv__
[[vk::image_format("rgba32f")]]
#endif
RWTexture2D<float4> prediction:register(u2);

#if NEURAL
#define ENABLE_NRC 1
#if UPDATE
#define NRC_UPDATE 1
#else
#define NRC_QUERY 1
#endif
#include "Nrc.hlsli"
RWStructuredBuffer<NrcPackedQueryPathInfo> qinfo:register(u3);
RWStructuredBuffer<NrcPackedTrainingPathInfo> tinfo:register(u4);
RWStructuredBuffer<NrcPackedPathVertex> vertices:register(u5);
RWStructuredBuffer<NrcRadianceParams> params:register(u6);
RWStructuredBuffer<uint> counters:register(u7);
#else
#define SHARC_ENABLE_RESPONSIVE_LIGHTING 0
#define SHARC_UPDATE UPDATE
#define SHARC_ENABLE_64_BIT_ATOMICS 0
#define HASH_GRID_ENABLE_64_BIT_ATOMICS 0
#include "SharcCommon.h"
RWStructuredBuffer<uint64_t> keys:register(u3);
RWStructuredBuffer<uint> locks:register(u4);
RWStructuredBuffer<SharcAccumulationData> accum:register(u5);
RWStructuredBuffer<SharcPackedData> voxels:register(u6);
#endif

struct Config{
#if NEURAL
    NrcConstants constants;
#else
    uint frame;
    uint capacity;
    float scale;
    float reserved;
    float4 origin;
#endif
};
#ifdef __spirv__
[[vk::push_constant]] Config cfg;
#else
ConstantBuffer<Config> cfg:register(b8);
#endif
[numthreads(8,8,1)]
void main(uint2 p:SV_DispatchThreadID){
#if !NEURAL
    uint frame=cfg.frame,capacity=cfg.capacity;
    float scale=cfg.scale;
    float4 origin=cfg.origin;
    SharcParameters table;
    table.hashGridParameters.cameraPosition=origin.xyz;
    table.hashGridParameters.logarithmBase=2;
    table.hashGridParameters.sceneScale=scale;
    table.hashGridParameters.levelBias=0;
    table.hashGridData.capacity=capacity;
    table.hashGridData.hashEntriesBuffer=keys;
    table.hashGridData.lockBuffer=locks;
    table.accumulationBuffer=accum;
    table.resolvedBuffer=voxels;
    table.radianceScale=1024;
#if RESOLVE
    uint i=p.x+p.y*512;
    if(i>=capacity)return;
    if(CLEAR){
        keys[i]=0;locks[i]=0;
        accum[i]=(SharcAccumulationData)0;
        voxels[i]=(SharcPackedData)0;
    }else{
        SharcResolveParameters r;
        r.cameraPositionPrev=origin.xyz;
        r.accumulationFrameNum=16;
        r.responsiveFrameNum=4;
        r.staleFrameNumMax=16;
        r.frameIndex=frame;
        SharcResolveEntry(i,table,r);
    }
    return;
#endif
#endif
    uint w,h;prediction.GetDimensions(w,h);
    uint2 record=p;
#if UPDATE
#if NEURAL
    uint2 dim=cfg.constants.trainingDimensions;
    if(any(p>=dim))return;
    uint state=(p.x+p.y*dim.x+cfg.constants.pad0*754877u)*747796405u+2891336453u;
    uint word=((state>>((state>>28u)+4u))^state)*277803737u;
    uint seed=(word>>22u)^word;
    // Partition the viewport into disjoint, nonempty pixel ranges.
    // Keep the SDK record address on the training grid even for odd sizes.
    uint2 lo=p*uint2(w,h)/dim;
    uint2 hi=(p+1u)*uint2(w,h)/dim;
    p=lo+((uint2(seed&65535u,seed>>16u)*(hi-lo))>>16u);
#else
    if(w*h>524288u){
        uint phase=frame;
        if(any(p>=(uint2(w,h)+1u)/2u))return;
        phase+=p.x+2*p.y;
        p=min(2*p+uint2(phase&1,(phase>>1)&1),uint2(w,h)-1);
    }
#endif
#endif
    if(p.x>=w||p.y>=h)return;
    uint2 step_y=uint2(0,h);
    float4 pos=visible[p+3*step_y];
    float4 nr=signals[p+2*step_y];
    float3 base=signals[p+3*step_y].rgb;
    float4 training=signals[p+6*step_y];
    bool valid=pos.w>0 && any(base>0.02f) && dot(nr.xyz,nr.xyz)>0.9f;
    float3 incoming=max(0,training.rgb)/max(0.02f,base);
#if NEURAL
    NrcBuffers buffers;
    NrcConstants constants=cfg.constants;
    buffers.queryPathInfo=qinfo;
    buffers.trainingPathInfo=tinfo;
    buffers.trainingPathVertices=vertices;
    buffers.queryRadianceParams=params;
    buffers.countersData=counters;
    NrcContext ctx=NrcCreateContext(constants,buffers,record);
    NrcPathState path=NrcCreatePathState(constants,0);
    float3 throughput=1,radiance=0;
    if(valid && (!UPDATE || training.w>0)){
        NrcSurfaceAttributes surface=(NrcSurfaceAttributes)0;
        surface.encodedPosition=NrcEncodePosition(pos.xyz,constants);
        surface.roughness=1;
        surface.diffuseReflectance=1;
        surface.shadingNormal=nr.xyz;
        surface.viewVector=nr.xyz;
        NrcUpdateOnHit(ctx,path,surface,max(visible[p].w,0.001f),0,throughput,radiance);
        radiance=incoming;
        if(UPDATE)NrcUpdateOnMiss(path);
    }
    NrcWriteFinalPathInfo(ctx,path,throughput,radiance);
#else
    SharcHitData hit;
    hit.positionWorld=pos.xyz;
    hit.normalWorld=nr.xyz;
#if UPDATE
    if(valid && training.w>0){
        SharcState state;
        SharcInit(state);
        SharcUpdateHit(table,state,hit,0,0.5f);
        SharcUpdateMiss(table,state,incoming);
    }
#else
    float3 value=0;
    bool found=valid && SharcGetCachedRadiance(table,hit,value,false);
    prediction[p]=found?float4(value,1):0;
#endif
#endif
}
