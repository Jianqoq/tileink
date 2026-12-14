if(any(pixel>=cfg.grid.xy))return;
    uint2 tile=pixel/16u;
    uint start=(tile.y*cfg.grid.w+tile.x)*cfg.grid.z;
    float4 bg=FETCH(scene_map,pixel);
    float4 z=FETCH(depth_map,pixel);
    float depth=z.a==0.0f?1.0f:dot(z.rgb,float3(255,65280,16711680))/16777215.0f;
    float3 light=float3(0,0,0);
    float trans=1.0f;
    for(uint w=0;w<cfg.grid.z;w++){
        uint mask=BIN(start+w);
        while(mask!=0u){
            uint k=uint(BIT(mask));
            mask&=mask-1u;
            uint i=(32u*w+k)*3u;
            float4 a=SPRITE(i);
            float4 b=SPRITE(i+1);
            float2 offset=float2(pixel)+0.5f-a.xy;
            float2 axis=b.xy-a.xy;
            float t=clamp(dot(offset,axis)/max(0.00001f,dot(axis,axis)),0.0f,1.0f);
            if(MIX(a.z,b.z,t)>depth)continue;
            float d=length(offset-axis*t);
            float alpha=(1.0f-t)*b.w*(1.0f-smoothstep(0.0f,max(0.75f,a.w+0.5f),d));
            light+=alpha*SPRITE(i+2).rgb;
            trans*=1.0f-alpha;
        }
    }
    float alpha=1.0f-(1.0f-bg.a)*trans;
    float4 value=float4(min(bg.rgb+light,float3(alpha,alpha,alpha)),alpha);
    WRITE(pixel,value);
