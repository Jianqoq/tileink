// The public render target is FP32. Keep the single RR result unchanged.
Texture2D<float4> filtered : register(t0);
Texture2D<float4> combined : register(t1);
RWTexture2D<float4> result : register(u2);
[numthreads(8,8,1)]
void copy_result(uint2 p : SV_DispatchThreadID){
    uint w,h;
    filtered.GetDimensions(w,h);
    if(p.x<w && p.y<h)result[p]=float4(filtered[p].rgb,combined[p].w);
}
