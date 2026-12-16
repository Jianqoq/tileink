// Octahedral unit vectors use 15 bits per axis plus a separate sign.
// Pack four UV sets and derivatives as half pairs. Choose full precision
// for large repeats, HDR vertex attributes or exact reference comparisons.
float2 fold_oct(float2 p) {
    return (1-abs(p.yx))*float2(p.x>=0?1:-1,p.y>=0?1:-1);
}
uint pack_unit(float4 v) {
    if(v.w==0)return 0;
    float2 p=v.xy/max(dot(abs(v.xyz),float3(1,1,1)),1e-20);
    if(v.z<0)p=fold_oct(p);
    uint2 u=uint2(round(saturate(p*0.5+0.5)*32767));
    return u.x|(u.y<<15)|(v.w<0?0x40000000u:0u);
}
float4 unpack_unit(uint u){
    float2 p=float2(u&32767,(u>>15)&32767)*(2.0/32767)-1;
    float3 n=float3(p,1-abs(p.x)-abs(p.y));
    if(n.z<0)n.xy=fold_oct(n.xy);
    return float4(normalize(n),(u&0x40000000u)?-1:1);
}
uint2 pack_pairs(float4 v){
    uint4 u=f32tof16(clamp(v,-65504,65504));
    return u.xz|(u.yw<<16);
}
float4 read_attr(Texture2D<float4> data,uint2 p,uint i,uint2 size){
    uint w,h;
    data.GetDimensions(w,h);
    if(w==3*size.x)return data.Load(int3(p+uint2(i%3,i/3)*size,0));
    uint k=i<3?0:(i-1)/2;
    uint4 u=asuint(data.Load(int3(p+uint2(k%2,k/2)*size,0)));
    if(i<2) return unpack_unit(u[i]);
    uint2 v=(i&1)?u.xy:u.zw;
    return float4(f16tof32(v&65535),f16tof32(v>>16)).xzyw;
}
