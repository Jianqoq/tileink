float4 surface_at(FrameRays frame,int2 p,float4 depth_sample){
    float2 xy=(float2(p)+0.5f)/frame.size.xy*float2(2,-2)+float2(-1,1);
    float depth=camera_depth(depth_sample,frame.cw.xy);
    float3 sight=frame.cx.xyz*xy.x+frame.cy.xyz*xy.y+frame.cz.xyz;
    return float4(frame.lo.xyz+depth*sight,depth);
}
// REBLUR receives incident radiance in YCoCg and normalized hit distance.
// Normalization matches the default A/B/C parameters for the integration.
float4 pack_radiance(float4 light,float z,float r){
    float y=dot(light.rgb,float3(0.25f,0.5f,0.25f));
    float weight=(1.0f-exp2(-200.0f*r*r))*sqrt(r);
    float range=(3.0f+0.1f*z)*(20.0f-19.0f*weight);
    float distance01=light.w<=0.0f?1.0f:clamp(light.w/range,0.0001f,1.0f);
    return float4(y,0.5f*(light.r-light.b),light.g-y,distance01);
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
