// Angular data may be nonuniform. Use exact brackets, fold only declared
// Type C symmetries, and leave unmeasured elevation ranges black.
float ti_candela(uint k){return asfloat(TI_RAW(k).x);}
float ti_bracket(uint k,uint n,float angle,out uint a,out uint b){
    a=0u;b=n-1u;
    if(n==1u)return 0;
    while(a+1u<b){
        uint mid=(a+b)/2u;
        if(ti_candela(k+mid)<=angle)a=mid;
        else b=mid;
    }
    return saturate((angle-ti_candela(k+a))/(ti_candela(k+b)-ti_candela(k+a)));
}
float ti_profile(uint id,float3 dir){
    uint4 info=TI_RAW(5);
    uint lo=0u,hi=info.y;
    while(lo<hi){
        uint mid=(lo+hi)/2u;
        uint4 entry=TI_RAW(info.x+mid);
        if(entry.x<id)lo=mid+1u;
        else if(entry.x>id)hi=mid;
        else{
            float3 axis=asfloat(TI_RAW(entry.y).xyz),u=asfloat(TI_RAW(entry.y+1u).xyz);
            uint vk=entry.y+2u,hk=vk+entry.z,k=hk+entry.w;
            float theta=degrees(acos(clamp(dot(dir,axis),-1,1)));
            if(theta<ti_candela(vk)||theta>ti_candela(hk-1u))return 0;
            float2 xy=float2(dot(dir,u),dot(dir,cross(axis,u)));
            float phi=any(xy!=0)?degrees(atan2(xy.y,xy.x)):0;
            float end=ti_candela(k-1u);
            if(end==360)phi=phi<0?phi+360:phi;
            else if(end==90)phi=min(abs(phi),180-abs(phi));
            else phi=abs(phi);
            uint v0,v1,h0,h1;
            float t=ti_bracket(vk,entry.z,theta,v0,v1);
            float s=ti_bracket(hk,entry.w,phi,h0,h1);
            uint a=k+h0*entry.z,b=k+h1*entry.z;
            return lerp(lerp(ti_candela(a+v0),ti_candela(a+v1),t),
                        lerp(ti_candela(b+v0),ti_candela(b+v1),t),s);
        }
    }
    return 1;
}
