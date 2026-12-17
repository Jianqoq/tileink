// Two 12-bit octahedral coordinates fit exactly in an FP32 integer.
// Keep identity, counts and both seed halves exact (no NaN bitcasts).
float2 ti_oct_fold(float2 p){
    return (1.0f-abs(p.yx))*float2(p.x<0?-1:1,p.y<0?-1:1);
}
float ti_pack_normal(float3 n){
    float2 v=n.xy/max(1e-20f,dot(abs(n),float3(1,1,1)));
    if(n.z<0.0f)v=ti_oct_fold(v);
    return dot(round(saturate(0.5f*v+0.5f)*4095.0f),float2(1,4096));
}
float4 ti_unpack_surface(float4 data){
    uint k=uint(data.x);
    float2 v=float2(k&4095u,k>>12u)*(2.0f/4095.0f)-1.0f;
    float3 n=float3(v,1.0f-abs(v.x)-abs(v.y));
    if(n.z<0.0f)n.xy=ti_oct_fold(v);
    return float4(normalize(n),data.y);
}
uint ti_unpack_seed(float4 data){return (uint(data.z)&65535u)|(uint(data.w)<<16u);}
