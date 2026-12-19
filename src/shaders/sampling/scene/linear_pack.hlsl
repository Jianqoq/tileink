// Pack only mip zero. If every indexed UV is (0,0), the four taps
// straddle the repeat seam. Preserve their original order in a 2x2 tile.
cbuffer Params : register(b0) { uint4 rect; uint4 dst; };
Texture2D<float4> source : register(t1);
RWTexture2D<float4> taps : register(u2);

[numthreads(8,8,1)]
void main(uint2 p : SV_DispatchThreadID){
    if(any(p>=dst.zw))return;
    uint2 uv=all(rect.zw==dst.zw)?p:p*(rect.zw-1u);
    uint w,h;
    source.GetDimensions(w,h);
    uint at=rect.x+uv.x+uv.y*rect.z;
    float4 c=source.Load(int3(at%w,rect.y+at/w,0));
    taps.GetDimensions(w,h);
    uint out_at=dst.x+p.x+p.y*dst.z;
    taps[uint2(out_at%w,dst.y+out_at/w)]=float4(decode_srgb(c.rgb),c.a);
}
