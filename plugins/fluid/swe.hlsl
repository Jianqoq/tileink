// Hydrostatic reconstruction with local Lax-Friedrichs flux. q=(h,hu,hv,foam).
float2 speed(float3 q) { return q.yz / max(q.x, 1e-4); }
float3 flux(float3 q, float2 n) {
    return q * dot(speed(q), n) + float3(0, .5*g*q.x*q.x*n);
}
float3 face(int2 a, int2 offset, float3 qa) {
    int2 b = a + offset;
    float za = bed[a].x, zb = bed[b].x;
    float3 qb = water[b].xyz;
    float2 n = offset;
    if (rest[b].x <= .001) {
        qb = float3(qa.x, reflect(qa.yz,n));
        zb = za;
    }
    float2 va = speed(qa), vb = speed(qb);
    float ha = max(0, qa.x + min(0, za-zb));
    float hb = max(0, qb.x + min(0, zb-za));
    float3 left = float3(ha, ha*va), right = float3(hb, hb*vb);
    float signal = max(abs(dot(va,n))+sqrt(g*ha), abs(dot(vb,n))+sqrt(g*hb));
    return .5*(flux(left,n)+flux(right,n)-signal*(right-left)
              +float3(0,g*(qa.x*qa.x-ha*ha)*n));
}
[numthreads(8,8,1)]
void advance(uint2 id:SV_DispatchThreadID) {
    if(any(id>=uint2(dims))) return;
    int2 a = id;
    float4 r=rest[a], q=water[a];
    if (r.x<=.001) { dst[a]=0; return; }
    int2 x=int2(1,0), y=int2(0,1);
    float3 next = q.xyz - (subDt/dx)*(face(a,x,q.xyz)+face(a,-x,q.xyz)+face(a,y,q.xyz)+face(a,-y,q.xyz));
    next.x=max(next.x,0);
    // Driven channel. An authored current supplies momentum, and open
    // head/tail rows maintain a reservoir at the initial stage.
    float2 v=speed(next);
    float2 flow=speed(r.xyz);
    v=lerp(v,flow,1-exp(-subDt*(.08+min(1,length(flow)))));
    if (a.y==1 || a.y==dims.y-2) next.x=r.x;
    v *= min(1.,max(0,.44*dx/subDt-sqrt(g*next.x))/max(.001,length(v)));
    float churn = bed[a].z;
    float2 from = float2(a)-v*subDt/dx;
    int2 u=floor(from);
    float2 t=frac(from);
    float foam=lerp(lerp(water[u].w,water[u+x].w,t.x),lerp(water[u+y].w,water[u+x+y].w,t.x),t.y);
    float source=churn*length(v)+saturate((length(v)-sqrt(g*next.x))*.65);
    dst[a]=float4(next.x,next.x*v,saturate(max(foam*exp(-1.2*subDt)+source*subDt, r.w)));
}
