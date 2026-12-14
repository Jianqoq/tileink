// Only the winning primitive fetches attributes. A hardware quad may
// straddle unrelated meshlets, so compute UV derivatives analytically.
static bool paged=false;
static uint page_debug,fragment_count;
static float4 dx01,dy01,dx23,dy23;
static float3 dxWorld,dyWorld;
float4 attribute_at(uint3 ids,uint field,float3 weights){
    return weights.x*READ(posed,page_xy(ids.x+field))+
           weights.y*READ(posed,page_xy(ids.y+field))+
           weights.z*READ(posed,page_xy(ids.z+field));
}
void resolve_visibility(inout Varying v,inout bool front,out float z){
    z=v.position.z;
    if(abs(v.data.z)<3)return;
    float4 hit=READ(before_pose,int2(v.position.xy));
    uint addr=uint(hit.x)+(uint(hit.y)<<16)-uint(abs(v.data.z)-3)*1024;
    if(addr>=dimensions(posed).y*1024)discard;
    float4 triangle_data=READ(posed,page_xy(addr));
    uint3 ids=addr+uint3(triangle_data.xyz);
    page_debug=uint(triangle_data.w);
    fragment_count=uint(hit.w);
    float4x4 m=COLUMNS(v.ma,v.mb,v.mc,v.md);
    float3 p0=READ(posed,page_xy(ids.x)).xyz;
    float3 p1=READ(posed,page_xy(ids.y)).xyz;
    float3 p2=READ(posed,page_xy(ids.z)).xyz;
    float4 a=mul(m,float4(p0,1)),b=mul(m,float4(p1,1)),c=mul(m,float4(p2,1));
    Edges e=edges_for(a,b,c);
    float2 size=float2(dimensions(before_pose));
    float3 q=edge_values(e,v.position.xy,size);
    float sum=q.x+q.y+q.z;
    float3 wt=q/sum;
    front=e.det>0;
    v.data.z=sign(v.data.z);
    v.position.z=z=hit.z;
    v.clip_w=dot(wt,float3(a.w,b.w,c.w));
    if(v.data.y==1||v.data.y==6||v.data.y==7)return;
    float3 x=v.normal,y=v.tangent.xyz,k=v.color.xyz;
    float3 n=attribute_at(ids,1,wt).xyz;
    float4 t=attribute_at(ids,3,wt);
    float3x3 model=transpose(float3x3(cross(y,k),cross(k,x),cross(x,y)))*v.data.z;
    v.normal=x*n.x+y*n.y+k*n.z;
    v.tangent=float4(mul(model,t.xyz),t.w*v.data.z);
    v.uv01=attribute_at(ids,2,wt);
    v.uv23=attribute_at(ids,5,wt);
    v.color=attribute_at(ids,4,wt);
    float3 sx=(e.x-wt*(e.x.x+e.x.y+e.x.z))*(2/(size.x*sum));
    float3 sy=(e.y-wt*(e.y.x+e.y.y+e.y.z))*(-2/(size.y*sum));
    dx01=attribute_at(ids,2,sx);dy01=attribute_at(ids,2,sy);
    dx23=attribute_at(ids,5,sx);dy23=attribute_at(ids,5,sy);
    dxWorld=mul(model,(p1-p0)*sx.y+(p2-p0)*sx.z);
    dyWorld=mul(model,(p1-p0)*sy.y+(p2-p0)*sy.z);
    paged=true;
}
float2 map_derivative(SAMPLE_IMAGE params,int row,int slot,float4 a,float4 b){
    float4 shift=READ(params,int2(17+slot*4,row));
    float4 cfg=READ(params,int2(18+slot*4,row));
    float2 u=cfg.xy*(cfg.z==0?a.xy:cfg.z==1?a.zw:cfg.z==2?b.xy:b.zw);
    return float2(shift.z*u.x-shift.w*u.y,shift.w*u.x+shift.z*u.y);
}
