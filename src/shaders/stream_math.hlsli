// Use a local origin for small projected triangles. Homogeneous edge
// functions also cover triangles intersecting the eye plane (w = 0).
struct Edges {float3 x,y,k;float2 origin;float det;};
Edges edges_for(float4 a,float4 b,float4 c){
    Edges e;
    float4 center=a.w>b.w?a:b;
    center=center.w>c.w?center:c;
    e.origin=center.w>0?center.xy/center.w:float2(0,0);
    float3 u=float3(a.xy-e.origin*a.w,a.w);
    float3 v=float3(b.xy-e.origin*b.w,b.w);
    float3 w=float3(c.xy-e.origin*c.w,c.w);
    float3 i=cross(v,w),j=cross(w,u),k=cross(u,v);
    e.det=dot(u,i);
    e.x=float3(i.x,j.x,k.x);
    e.y=float3(i.y,j.y,k.y);
    e.k=float3(i.z,j.z,k.z);
    return e;
}
float3 edge_values(Edges e,float2 center,float2 size){
    float2 p=center/size*float2(2,-2)+float2(-1,1)-e.origin;
    return p.x*e.x+p.y*e.y+e.k;
}
uint2 page_xy(uint addr){return uint2(addr%1024,addr/1024);}
