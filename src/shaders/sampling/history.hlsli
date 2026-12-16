// Surface = unit normal and linear depth. Callers supply stable IDs and
// current-to-previous pixel displacement. Rejected donors are never clamped.
bool ti_compatible(float4 a,float4 b,uint2 ids,float2 gate){
    return ids.x==ids.y && min(a.w,b.w)>0.0f && all(isfinite(a)) && all(isfinite(b))
        && abs(a.w-b.w)<=gate.x*min(a.w,b.w)
        && abs(dot(a.xyz,a.xyz)-1.0f)<0.001f && abs(dot(b.xyz,b.xyz)-1.0f)<0.001f
        && dot(a.xyz,b.xyz)>=gate.y;
}
int2 ti_previous(uint2 p,uint2 size,float2 motion){
    float2 q=floor(float2(p)+0.5f+motion);
    return all(q>=0.0f)&&all(q<float2(size))?int2(q):int2(-1,-1);
}
// Current observation = mean, sample variance, count. Previous state is
// the prior budget output's yz. A cut or a rejected donor passes valid=false.
float4 ti_history(float3 obs,float2 old,bool valid){
    if(!valid)return float4(obs,0.0f);
    float d=obs.x-old.x;
    float variance=0.75f*(old.y+0.25f*d*d)+0.25f*(obs.z>1.0f?obs.y:old.y);
    return float4(old.x+0.25f*d,variance,obs.z,abs(d));
}
