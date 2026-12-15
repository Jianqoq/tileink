if(any(p>=uint3(params.extent).xy))return;
    uint bin=(p.y/16u)*params.extent.z+p.x/16u;
    float4 bg=READ(scene_map);
    // Analytic curves run after temporal reconstruction at display resolution.
    uint2 depth_extent;
    DEPTH_SIZE(depth_extent);
    uint2 at_depth=min(uint2(float2(p+0.5f)*float2(depth_extent)/float2(params.extent.xy)),depth_extent-1u);
    float4 z=READ_Z(at_depth);
    float depth=z.a==0.0f?1.0f:dot(z.rgb,float3(255,65280,16711680))/16777215.0f;
    float4 sum=float4(0,0,0,0);
    float trans=1.0f;
    for(uint i=TILE(bin);i<TILE(bin+1);i++){
        uint k=3u*TILE(i);
        float4 a=DATA(k);
        float4 b=DATA(k+1);
        float2 offset=float2(p)+0.5f-a.xy;
        float2 axis=b.xy-a.xy;
        float u=clamp(dot(offset,axis)/max(1.e-10f,dot(axis,axis)),0.0f,1.0f);
        float4 at=MIX(a,b,u);
        if(at.z>depth)continue;
        float d=length(offset-axis*u);
        float width=max(at.w,params.width);
        // Unit-width box convolved with a projected strip. Preserve its
        // integral when widening it for visibility at low resolution.
        float coverage=clamp(0.5f*(1.0f+width)-d,0.0f,min(1.0f,width));
        float4 c=DATA(k+2);
        float alpha=c.a*coverage*(at.w/max(width,1.e-10f));
        // Weighted transparency at overlaps, exact alpha transmittance.
        sum+=float4(c.rgb,1.0f)*alpha;
        trans*=1.0f-alpha;
    }
    float4 value=bg*trans+sum*((1.0f-trans)/max(sum.a,1.e-10f));
    WRITE(value);
