// Sum individual log luminances, so partial edge tiles have their true
// pixel weight. One reduction per tile, then one workgroup per image.
groupshared float partial[256];

#ifdef RESOLVE_METER
Texture2D<float> sums:register(t0);
#ifdef __spirv__
[[vk::image_format("r32f")]]
#endif
RWTexture2D<float> gain:register(u1);
cbuffer Params:register(b2){float4 settings;};
[numthreads(256,1,1)]
#else
Texture2D<float4> source:register(t0);
SamplerState bilinear:register(s2);
#ifdef __spirv__
[[vk::image_format("r32f")]]
#endif
RWTexture2D<float> tile:register(u1);
[numthreads(16,16,1)]
#endif
void main(uint2 p:SV_DispatchThreadID,uint2 group:SV_GroupID,uint lane:SV_GroupIndex){
    uint w,h;
    float value=0;
#ifdef RESOLVE_METER
    sums.GetDimensions(w,h);
    for(uint i=lane;i<w*h;i+=256u)value+=sums[uint2(i%w,i/w)];
#else
    source.GetDimensions(w,h);
    uint2 extent=uint2(1,1)<<firstbithigh(uint2(w,h));
    if(all(p<extent)){
        float2 uv=(float2(p)+0.5)/float2(extent);
        float3 rgb=clamp(source.SampleLevel(bilinear,uv,0).rgb,0,65504);
        value=log2(max(1e-4,dot(rgb,float3(0.299,0.587,0.114))));
    }
#endif
    partial[lane]=value;
    [unroll] for(uint n=128;n>0;n>>=1){
        GroupMemoryBarrierWithGroupSync();
        if(lane<n)partial[lane]+=partial[lane+n];
    }
    if(lane==0){
#ifdef RESOLVE_METER
        float stops=log2(0.042)-partial[0]*settings.w;
        gain[uint2(0,0)]=exp2(clamp(clamp(stops,settings.y,settings.z)+settings.x,-6,6));
#else
        tile[group]=partial[0];
#endif
    }
}
