uint base=(index/128u)*6u;
    uint slot=index%128u;
    float4 origin=EMITTER(base);
    float4 launch=EMITTER(base+1);
    float4 params=EMITTER(base+2);
    float4 color=EMITTER(base+3);
    float4 sizes=EMITTER(base+4);
    float4 opacity=EMITTER(base+5);
    // A closed-form ballistic solution lets the editor seek without
    // replaying prior frames. The tail samples the same birth trajectory.
    float cycle=params.y>0.0f?origin.w/params.x-float(slot)/params.y:0.0f;
    float t=cycle-floor(cycle);
    uint seed=uint(params.w)^slot*137u^uint(max(floor(cycle),0.0f))*769u;
    float3 noise=float3(rand01(seed),rand01(seed+1),rand01(seed+2))*2.0f-1.0f;
    float3 speed=launch.xyz+noise*launch.w;
    float age=t*params.x;
    if(params.y<0.0f){
        uint offset=base+6u+slot*2u;
        float4 src=EMITTER(offset);
        float4 v=EMITTER(offset+1u);
        age=origin.w-v.w;
        uint id=uint(max(v.w*60.0f+0.5f,0.0f))*31u+slot;
        float2 along=v.xy/max(length(v.xy),0.001f);
        float2 across=float2(-along.y,along.x)*(rand01(id)<0.5f?-1.0f:1.0f);
        float2 at=src.xz+v.z*(across*(0.5f+rand01(id+1u))+along*(rand01(id+2u)-0.5f));
        origin.xyz=float3(at.x,src.y,at.y);
        float2 jet=0.22f*v.xy+across*(0.6f+2.4f*rand01(id+3u));
        speed=float3(jet.x,0.55f+(1.1f+1.5f*rand01(id+4u))*src.w,jet.y);
        t=age/max(0.001f,2.0f*speed.y/color.a);
        cycle=age;
        params.y=t<1.0f && age<params.x && src.w>0.0f?128.0f:0.0f;
        opacity*=sqrt(src.w);
        sizes*=0.35f+rand01(id+5u);
    }
    float tail=max(age-params.z,0.0f);
    float3 halfAccel=float3(0,-0.5f*color.a,0);
    float4 head=CLIP(origin.xyz+age*(speed+age*halfAccel));
    float4 endp=CLIP(origin.xyz+tail*(speed+tail*halfAccel));
    if(endp.w<0.0001f)endp=head;
    float2 extent=float2(cfg.grid.xy);
    float2 center=head.xy/max(head.w,0.0001f)*float2(0.5f,-0.5f)+0.5f;
    float2 enduv=endp.xy/max(endp.w,0.0001f)*float2(0.5f,-0.5f)+0.5f;
    float radius=curve4(sizes,t)*extent.y*0.5f/max(head.w,0.0001f);
    bool active=cycle>=0.0f && float(slot)<params.y && head.w>0.0001f && head.z>=0 && head.z<=head.w;
    float4 start=float4(center*extent,head.z/max(head.w,0.0001f),active?radius:0.0f);
    float4 finish=float4(enduv*extent,endp.z/max(endp.w,0.0001f),curve4(opacity,t));
    STATE(index*3u,start);
    STATE(index*3u+1u,finish);
    STATE(index*3u+2u,color);
