// The current sample never determines its own inclusion probability.
// Carry moments of log luminance across a stable receiver, not across
// disocclusion. Treat paired allocations as caps. Stable pixels may return work.
#if TI_ALLOCATE
float4 ti_moments(uint2 p,out float4 pilot){
    pilot=float4(3,0,0,0);
    if(TI_RAW(22).x==0u)return 0;
    uint2 row=uint2(0,settings.region.y);
    float2 uv=float2(p)+0.5f+TI_LOAD(primary_hits,p+2*row).xy;
    if(!all(uv>=0) || !all(uv<float2(settings.region.xy)))return 0;
    uint2 q=uint2(uv);
    float4 a=TI_LOAD(primary_hits,p),b=TI_LOAD(moment_hits,q);
    if(dot(a.xyz,b.xyz)<0.96f || TI_LOAD(primary_hits,p+row).x!=TI_LOAD(moment_hits,q+row).x)return 0;
    float4 old=TI_LOAD(moment_hits,q+3*row),now=TI_LOAD(primary_hits,p+3*row);
    if(old.w<=0 || now.w<=0 || distance(old.xyz,now.xyz)>max(0.001f,a.w*0.04f))return 0;
    pilot=TI_LOAD(cost_in,q);
    return TI_LOAD(moments_in,q);
}
// Metallic, roughness and transmission at the primary receiver.
float3 ti_receiver_material(uint2 p){
    uint obj=uint(TI_LOAD(primary_hits,p+uint2(0,settings.region.y)).x);
    if(obj<ti_table(objects,0u).x){
        uint m=objects.Load(88+80*obj);
        if(m<TI_ROWS(0).y)return float3(read_image(0,int2(1,m)).xy,read_image(0,int2(8,m)).z);
    }
    return float3(0,1,0);
}
uint ti_retained(uint2 p,uint n,float4 h,float3 pilot,float target){
    uint count=ti_stop(n,h,pilot,target);
    if(count==n || TI_RAW(0).x==0u || asfloat(TI_RAW(22).z)>=0.25f)return count;
    float3 material=ti_receiver_material(p);
    return max(count,ti_highlight_floor(n,h,material.y,material.z));
}
float ti_risk(uint2 p,float4 h,float segments){
    uint2 row=uint2(0,settings.region.y);
    if(TI_LOAD(primary_hits,p+3*row).w<=0)return ti_priority(0.25f,1,0);
    float confidence=saturate((h.z-1)*0.25f);
    float3 material=ti_receiver_material(p);
    float risk=1.0f+1.2f*material.z+material.x*(1-material.y);
    float4 a=TI_LOAD(primary_hits,p);
    uint2 q=uint2(p.x,min(p.y+1,settings.region.y-1));
    float4 b=TI_LOAD(primary_hits,q);
    risk+=saturate(1-dot(a.xyz,b.xyz)+abs(a.w-b.w)/max(0.001f,0.05f*a.w));
    // Convert variance of a frame mean to per-path deviation. Cap isolated
    // fireflies and retain a floor for newly visible or low-energy surfaces.
    float noise=min(4.0f,sqrt(max(0,h.y*h.w))*6.0f);
    float deviation=lerp(risk,0.35f*risk+noise+0.25f*saturate(h.x),confidence);
    return ti_priority(deviation,segments,confidence*0.65f);
}
void ti_allocate(uint2 p){
    float4 cost,other_cost;
    float4 h=ti_moments(p,cost);
    uint n=settings.features.z;
    float target=asfloat(TI_RAW(22).y);
    uint left=ti_retained(p,n,h,cost.yzw,target);
    uint2 other=p+uint2(1,0);
    if(other.x>=settings.region.x){TI_STORE(p,float4(h.xyz,left));return;}
    float4 k=ti_moments(other,other_cost);
    uint right=ti_retained(other,n,k,other_cost.yzw,target);
    // A neighbor can only spend released work. Never cut an uncertain
    // pixel just because its partner is noisier, or charge a donor twice.
    if((left<n)!=(right<n)){
        float a=ti_risk(p,h,cost.x),b=ti_risk(other,k,other_cost.x);
        uint shift=min(max(1u,n/4u),uint(0.5f+0.5f*n*abs(a-b)/(a+b)));
        if(a>b && left==n)left+=min(shift,n-right);
        if(b>a && right==n)right+=min(shift,n-left);
    }
#if TI_COMPACT
    if(max(left,right)>n)ti_enqueue(p.x+p.y*settings.region.x+uint(right>n),false);
#endif
    TI_STORE(p,float4(h.xyz,left));
    TI_STORE(other,float4(k.xyz,right));
}
#else
uint ti_budget(uint2 p){
#if TI_VARIANCE
    return uint(TI_LOAD(allocation,p).w);
#else
    return settings.features.z;
#endif
}
#if TI_VARIANCE
void ti_learn_variance(uint2 p,float4 sample_sum,uint budget){
    float4 h=TI_LOAD(allocation,p);
    float x=log2(1+max(0,dot(sample_sum.rgb,float3(0.2126f,0.7152f,0.0722f))));
    float age=min(12,h.z+1);
    float delta=x-h.x;
    float variance=(1-rcp(age))*(h.y+delta*delta/age);
    moments_out[p]=float4(h.x+delta/age,variance,age,budget);
}
#endif
#endif
