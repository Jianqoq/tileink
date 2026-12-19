// Intersect neighboring pixel rays with this triangle's plane by solving
// homogeneous barycentrics. Works even for an infinite far plane.
float2 weights_at(float2 pixel,float3 origin,float3 a,float3 e,float3 f,float2 fallback){
    float2 q=(pixel/settings.region.xy-0.5f)*float2(2,-2);
    float4 h=float4(q,0,1);
    float4 r0=asfloat(TI_RAW(0)),r1=asfloat(TI_RAW(1)),r2=asfloat(TI_RAW(2)),r3=asfloat(TI_RAW(3));
    // Subtract the instance origin in homogeneous space before evaluating
    // pixel offsets. Both very distant neighbors can round to the same world X.
    r0-=origin.x*r3; r1-=origin.y*r3; r2-=origin.z*r3;
    float4 v=float4(dot(r0,h),dot(r1,h),dot(r2,h),dot(r3,h));
    float3 t=v.xyz-a*v.w;
    // The third column now holds the z=1 endpoint at screen center.
    // Evaluate both endpoints at this neighbor before solving its plane hit.
    float4 k=float4(q,1,0);
    float4 end=float4(dot(r0,k),dot(r1,k),dot(r2,k),dot(r3,k));
    float3 d=end.xyz-a*end.w;
    // Cramer numerators contain the homogeneous weight as well. Divide it
    // out before differencing. An infinite far plane may have v.w == 0.
    float3 plane=cross(e,f);
    float det=dot(plane,d)*v.w-dot(plane,t)*end.w;
    if(det==0) return fallback;
    float2 uv=float2(dot(cross(t,f),d),dot(cross(e,t),d))/det;
    return all(isfinite(uv))?uv:fallback;
}
