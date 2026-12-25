// Recompose camera-visible emission in scene-linear space. Only the
// reflected lighting has been reprojected to a virtual surface by RR.
cbuffer Params : register(b0){
    float2 jitter_delta, sample_offset;
    row_major float4x4 clip_to_world, previous_clip;
};
Texture2D<float4> filtered : register(t1);
Texture2D<float4> combined : register(t2);
Texture2D<float4> layers : register(t3);
RWTexture2D<float4> result : register(u4);

float3 ink(uint2 p,uint gb){
    return f16tof32(uint3(asuint(layers[p].w)>>16u,gb&65535u,(gb>>16u)&32767u));
}
float3 neighbor(int2 p,uint h,float3 fallback){
    uint gb=asuint(layers[p+int2(0,2*h)].w);
    return (gb&0x80000000u)!=0?ink(p,gb):fallback;
}
[numthreads(8,8,1)]
void copy_result(uint2 p : SV_DispatchThreadID){
    uint w,h;
    filtered.GetDimensions(w,h);
    if(p.x>=w || p.y>=h)return;
    float3 color=filtered[p].rgb;
    uint gb=asuint(layers[p+uint2(0,2*h)].w);
    [branch]if((gb&0x80000000u)!=0){
        // Recenter the current frame's jittered samples. Keep a tap on
        // the same layer at mirror silhouettes and viewport boundaries.
        int2 a=int2(p), b=clamp(a-int2(sign(sample_offset)),0,int2(w,h)-1);
        float2 t=saturate(abs(sample_offset));
        float3 e=ink(p,gb);
        color+=lerp(lerp(e,neighbor(int2(b.x,a.y),h,e),t.x),
                    lerp(neighbor(int2(a.x,b.y),h,e),neighbor(b,h,e),t.x),t.y);
    }
    result[p]=float4(color,combined[p].w);
}
