// Keep FP32 operation order consistent between the Compute and RayGen
// entries and the DXIL Path filter. Stage-specific contraction of a
// dot product can otherwise select a neighboring sky texel on a later hit.
#define TI_ORDERED_MATH 1
float ti_rg_dot(float2 a,float2 b){
    precise float xy=mad(a.x,b.x,a.y*b.y);
    return xy;
}
float ti_rg_dot(float3 a,float3 b){
    precise float xyz=mad(a.z,b.z,ti_rg_dot(a.xy,b.xy));
    return xyz;
}
float ti_rg_dot(float4 a,float4 b){
    precise float result=mad(a.w,b.w,ti_rg_dot(a.xyz,b.xyz));
    return result;
}
// This order is shared by the sun's facing test and microfacet reflection.
float ti_rg_incidence(float3 a,float3 b){
    precise float result=mad(a.y,b.y,mad(a.x,b.x,a.z*b.z));
    return result;
}
float3 ti_rg_mul(float3x3 m,float3 v){
    float3x3 h=transpose(m);
    precise float3 result=mad(h[2],v.z,mad(h[0],v.x,h[1]*v.y));
    return result;
}
float3 ti_rg_position(float3x4 m,float3 v){
    precise float3 result=ti_rg_mul((float3x3)m,v)+float3(m[0].w,m[1].w,m[2].w);
    return result;
}
float4 ti_rg_project(float4x4 m,float3 v){
    float4 p=float4(v,1);
    return float4(ti_rg_dot(m[0],p),ti_rg_dot(m[1],p),ti_rg_dot(m[2],p),ti_rg_dot(m[3],p));
}
float3 ti_rg_lerp(float3 a,float3 b,float t){
    precise float3 result=mad(t,b-a,a);
    return result;
}
float4 ti_rg_lerp(float4 a,float4 b,float t){
    precise float4 result=mad(t,b-a,a);
    return result;
}
float2 ti_rg_unit(float2 a){return a*rsqrt(ti_rg_dot(a,a));}
float3 ti_rg_unit(float3 a){return a*rsqrt(ti_rg_dot(a,a));}
float4 ti_rg_unit(float4 a){return a*rsqrt(ti_rg_dot(a,a));}

float3 ti_rg_plane(float3x3 m,float3 x,float3 y,float3 z){
    float3 u=y-x,v=z-x,w=z-y;
    // The narrow end of a sliver can lose the sign of its fold
    // if two long, nearly parallel edges are transformed separately.
    // Use the two shorter adjacent edges, preserving the winding.
    float a=ti_rg_dot(u,u),b=ti_rg_dot(v,v),c=ti_rg_dot(w,w);
    if(c<max(a,b)){
        if(a<b)v=w;
        else u=-w;
    }
    precise float3 result=cross(ti_rg_mul(m,u),ti_rg_mul(m,v));
    return result;
}

// Scope these operations to the generated kernel. Queued compute
// variants continue to use the ordinary intrinsics.
#define dot ti_rg_dot
#define normalize ti_rg_unit
