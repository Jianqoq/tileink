// A weighted log-luminance histogram. Keep the first moment within each
// bin so a uniform wall does not change exposure in half-stop steps.
cbuffer Meter:register(b3) {
    float4 limits;    // compensation, minimum EV, maximum EV, log2 target
    float4 selection; // low/high cumulative mass, centre preference, reserved
    float4 timing;    // elapsed seconds (-1 => snap), to bright, to dark, knee EV
};
#ifdef RESOLVE_HISTOGRAM
Texture2D<float> histogram:register(t0);
Texture2D<float4> previous:register(t1);
#ifdef __spirv__
[[vk::image_format("rgba32f")]]
#endif
RWTexture2D<float4> result:register(u2);
groupshared float2 stripe[1024];
groupshared float mass[64];
groupshared float moment[64];

float adapt(float last,float target) {
    float delta=target-last;
    float distance=abs(delta);
    float travel=timing.x*(delta<0?timing.y:timing.z);
    // Linear outside the knee. Split a frame that crosses it exactly so the
    // curve is independent of frame rate, even after a long frame.
    float straight=max(distance-timing.w,0);
    if(travel<=straight)return last+sign(delta)*travel;
    float remaining=min(distance,timing.w)*exp(-(travel-straight)/timing.w);
    return target-sign(delta)*remaining;
}
[numthreads(1024,1,1)]
void main(uint lane:SV_GroupIndex) {
    uint width,rows;
    histogram.GetDimensions(width,rows);
    uint i=lane&63u;
    float2 accum=0;
    for(uint row=lane>>6;row<rows;row+=16u) {
        accum+=float2(histogram[uint2(2*i,row)],histogram[uint2(2*i+1,row)]);
    }
    stripe[lane]=accum;
    GroupMemoryBarrierWithGroupSync();
    if(lane<64u) {
        float2 total=0;
        [unroll]for(uint j=0;j<16;j++)total+=stripe[lane+64*j];
        mass[i]=total.x;
        moment[i]=total.y;
    }
    GroupMemoryBarrierWithGroupSync();
    if(lane!=0)return;
    float total=0;
    [unroll]for(uint k=0;k<64;k++)total+=mass[k];
    float2 bounds=selection.xy*total;
    float consumed=0,kept=0,sum=0;
    [loop]for(uint bin=0;bin<64;bin++){
        float weight=mass[bin];
        float end=consumed+weight;
        // Fractional boundary bins count even when both cuts fall in one bin.
        float keep=max(0,min(end,bounds.y)-max(consumed,bounds.x));
        if(keep>0) {
            sum+=keep*(-14.0+0.5*(float(bin)+moment[bin]/weight));
            kept+=keep;
        }
        consumed=end;
    }
    float mean=kept>0?sum/kept:limits.w;
    float target=clamp(limits.w-mean,limits.y,limits.z);
    float current=target;
    [branch]if(timing.x>=0){
        float prior=clamp(previous[uint2(0,0)].y,limits.y,limits.z);
        current=adapt(prior,target);
    }
    // Display gain, adapted EV, target EV, measured log luminance.
    result[uint2(0,0)]=float4(exp2(clamp(current+limits.x,-6,6)),current,target,mean);
}
#else
Texture2D<float4> source:register(t0);
SamplerState bilinear:register(s1);
#ifdef __spirv__
[[vk::image_format("r32f")]]
#endif
RWTexture2D<float> tile:register(u2);
groupshared uint counts[64];
groupshared uint fractions[64];

[numthreads(16,16,1)]
void main(uint2 xy:SV_GroupThreadID,uint2 group:SV_GroupID,uint lane:SV_GroupIndex) {
    if(lane<64){
        counts[lane]=0;
        fractions[lane]=0;
    }
    GroupMemoryBarrierWithGroupSync();
    uint w,h;
    source.GetDimensions(w,h);
    uint2 extent=min(uint2(w,h),1024u);
    [unroll]for(uint k=0;k<4;k++) {
        uint2 p=group*32+xy+uint2(k&1u,k>>1u)*16;
        if(all(p<extent)){
            float2 uv=(float2(p)+0.5)/float2(extent);
            float3 rgb=source.SampleLevel(bilinear,uv,0).xyz;
            float luminance=dot(clamp(rgb,0,65504),float3(0.2126,0.7152,0.0722));
            float logY=log2(max(luminance,0.00006103515625));
            float bucket=(logY+14)*2;
            uint bin=min(uint(bucket),63u);
            float2 pos=2*uv-1;
            float centre=saturate(1-dot(pos,pos));
            uint weight=max(1u,uint(round(256*lerp(1.0,centre*centre,selection.z))));
            // At most 1024 * 256 * 4096 per shared counter.
            if(all(isfinite(rgb))){
                InterlockedAdd(counts[bin],weight);
                InterlockedAdd(fractions[bin],weight*uint(round(frac(bucket)*4096)));
            }
        }
    }
    GroupMemoryBarrierWithGroupSync();
    if(lane<64){
        uint row=group.y*((extent.x+31)/32)+group.x;
        tile[uint2(lane*2,row)]=float(counts[lane]);
        tile[uint2(lane*2+1,row)]=float(fractions[lane])/4096;
    }
}
#endif
