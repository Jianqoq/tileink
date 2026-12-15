float support(float4 p,float3 lo,float3 hi){
    float3 top=max(p.xyz*lo,p.xyz*hi);
    return dot(top,float3(1,1,1))+p.w+0.000002f*(dot(abs(top),float3(1,1,1))+abs(p.w)+1.0f);
}
bool outside(float4x4 m,float3 a,float3 b){
    float4 x=m[0],y=m[1],z=m[2],w=m[3];
    return support(w+x,a,b)<0||support(w-x,a,b)<0||support(w+y,a,b)<0||
        support(w-y,a,b)<0||support(z,a,b)<0||support(w-z,a,b)<0;
}
// Same conservative perspective derivative as the CPU path, including
// off-axis bounds, non-uniform scales and intersection with the near plane.
float projected_error_scale(float4x4 m,float3 a,float3 b,float2 size,uint axis){
    if(outside(m,a,b))return 0;
    float4 x=m[0],y=m[1],w=m[3];
    float nearest=-support(-w,a,b);
    if(nearest<=0||support(-m[2],a,b)>=0)return asfloat(0x7f800000u);
    float2 ndc=float2(max(support(x,a,b),support(-x,a,b)),max(support(y,a,b),support(-y,a,b)))/nearest;
    float3 bound=axis==1?abs(float3(x.x,y.x,w.x)):axis==2?abs(float3(x.y,y.y,w.y)):
        axis==3?abs(float3(x.z,y.z,w.z)):float3(length(x.xyz),length(y.xyz),length(w.xyz));
    float2 slope=(bound.xy+ndc*bound.z)*size*(0.5f/nearest);
    return length(slope);
}
float projected_scale(float4x4 m,float3 a,float3 b,float2 size){
    return projected_error_scale(m,a,b,size,0);
}
