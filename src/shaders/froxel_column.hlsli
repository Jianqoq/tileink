    float4 size=params.volume;
    if(any(p>=uint2(size.xy)))return;
    float2 uv=(float2(p)+0.5f)/size.xy;
    float4 h=TRANSFORM(params.inverse_camera,float4(uv*float2(2,-2)+float2(-1,1),0.5f,1));
    float3 dir=normalize(h.xyz-params.eye.xyz*h.w);
    float3 ambient=fog_ambient(params,sky_map);
    float4 integrated=float4(0,0,0,1);
    float begin=0.0f;
    for(uint z=0u;z<uint(size.z);z++){
        float end=exp2(float(z+1u)*size.w/size.z)-1.0f;
        float3 world=params.eye.xyz+dir*(0.5f*(begin+end));
        float density=params.strength.w*exp(clamp(-0.24f*world.y,-60.0f,20.0f));
        for(int i=0;i<4;i++){
            float4 sphere=medium.spheres[i];
            if(sphere.w>0.0f){
                float3 rel=(world-sphere.xyz)/sphere.w;
                float w=saturate(1.0f-dot(rel,rel));
                density+=medium.densities[i]*w*w;
            }
        }
        float3 source=ambient;
        if(density>0.0f)source+=incident_fog(params,medium,world,dir,medium_visibility(params,shadow_map,uv,0.5f*(begin+end)));
        float4 cell=clamp(float4(source,density),float4(0,0,0,0),float4(65504,65504,65504,65504));
        float4 prior=TRANSFORM(medium.previous,float4(world,1));
        if(medium.info.y>0.0f&&prior.w>0.0f){
            float2 old=prior.xy/prior.w*float2(0.5f,-0.5f)+0.5f;
            float layer=log2(1.0f+length(world-medium.eye.xyz))*size.z/size.w-0.5f;
            if(all(old>=0.0f)&&all(old<=1.0f)&&layer>=0.0f&&layer<=size.z-1.0f){
                float4 last=volume_at(glow_map,size,old,layer);
                float3 diff=abs(cell.rgb-last.rgb)/(cell.rgb+last.rgb+0.01f);
                float change=max(max(diff.x,diff.y),diff.z);
                change=max(change,abs(cell.a-last.a)/max(0.0001f,max(cell.a,last.a)));
                cell.rgb=MIX(cell.rgb,last.rgb,0.78f*(1.0f-smoothstep(0.08f,0.45f,change)));
            }
        }
        float transmit=exp(-cell.a*(end-begin));
        integrated.rgb+=integrated.a*(1.0f-transmit)*cell.rgb;
        integrated.a*=transmit;
        uint2 dst=p+uint2(0,z*uint(size.y));
        SAVE_FOG(dst,cell,integrated);
        begin=end;
    }
}
#undef SAVE_FOG
