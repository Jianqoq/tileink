float4 surface_at(FrameRays frame,int2 p,float4 depth_sample){
    float2 xy=(float2(p)+0.5f)/frame.size.xy*float2(2,-2)+float2(-1,1);
    float depth=camera_depth(depth_sample,frame.cw.xy);
    float3 sight=frame.cx.xyz*xy.x+frame.cy.xyz*xy.y+frame.cz.xyz;
    return float4(frame.lo.xyz+depth*sight,depth);
}
float4 incoming(SCENE_ARGS float3 o,float3 d,float eps){
    RayHit h=closest_hit(SCENE_PASS o,d,cfg.cx.w,false);
    if(h.material==0u)return float4(0,0,0,0);
    float3 point_ws=o+d*h.t;
    float3 light=cfg.sun.xyz;
    float3 color=DATA(objects,h.material+1u).rgb;
    float nl=dot(h.n,light);
    if(cfg.cz.w>0.0f && nl>0.0f && closest_hit(SCENE_PASS point_ws+h.n*max(eps,h.t*2.e-6f),light,1.e30f,true).material==0u)
        color+=DATA(objects,h.material).rgb*cfg.power.rgb*(nl/PI_PT);
    return float4(min(color,65504.0f),min(h.t,65504.0f));
}
