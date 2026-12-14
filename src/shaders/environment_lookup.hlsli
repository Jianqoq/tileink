// Shared lat-long convention. The lower half of the atlas holds prefiltered lighting.
float3 environment_at(IMAGE sky,float3 dir){
    float azimuth=abs(dir.x)+abs(dir.z)>1e-7f?atan2(dir.z,dir.x):0.0f;
    float2 p=float2(azimuth+3.14159265f,acos(clamp(dir.y,-1.0f,1.0f)))*81.48733086f-0.5f;
    int2 lo=int2(floor(p));
    int l=(lo.x+512)%512,r=(l+1)%512,t=max(0,lo.y),b=min(255,lo.y+1);
    float2 f=p-floor(p);
    return MIX(MIX(FETCH(sky,int2(l,t)).rgb,FETCH(sky,int2(r,t)).rgb,f.x),
                       MIX(FETCH(sky,int2(l,b)).rgb,FETCH(sky,int2(r,b)).rgb,f.x),f.y);
}
