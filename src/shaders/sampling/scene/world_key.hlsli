// This gate never inspects the random direction being sampled. The BSDF
// remains the full proposal when the incident-light model isn't useful.
bool ti_wants_guide(bool valid,float diffuse,float glass,float back,float throughput){
    return valid && diffuse>=0.5f && glass<=0 && back<=0 && throughput*diffuse>0.02f;
}
// Keep the first sample stable under a stationary camera. Adjacent path
// indices always query complementary levels, including on resumed paths.
bool ti_fine_probe(uint index,uint2 p,uint bounce){
    return ((index^ti_pcg(p.x+ti_pcg(p.y))^bounce)&1u)!=0u;
}
// One vote per observation. A fold, object boundary or a large change
// in indirect energy refines the cell by a factor of four along each axis.
bool ti_refine(float alignment,float a,float b){
    return alignment<0.95f || abs(a-b)>0.65f*(a+b)+0.02f;
}
float4 ti_world_tag(float3 pos,uint obj,bool fine){
    return float4(floor(pos*(fine?16.0f:4.0f)),float(obj+1u)*(fine?-1.0f:1.0f));
}
// Adjacent bins share the spatial hash and are revalidated independently.
// Even a one-pixel guide has one representable bin.
uint ti_world_base(float4 tag,uint count){
    uint4 c=asuint(int4(tag));
    uint h=ti_pcg(ti_pcg(ti_pcg(c.x)^c.y)^c.z)^ti_pcg(c.w);
    return (h%max(1u,count/4u))*4u;
}
uint ti_world_bin(float3 d){return uint(d.x>0)+2*uint(d.z>0);}
