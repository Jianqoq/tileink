if(any(tile>=(cfg.grid.xy+15u)/16u))return;
    float2 lo=float2(tile*16u);
    uint start=(tile.y*cfg.grid.w+tile.x)*cfg.grid.z;
    for(uint w=0;w<cfg.grid.z;w++){
        uint bits=0;
        for(uint k=0;k<32u;k++){
            uint i=(w*32u+k)*3u;
            float4 a=SPRITE(i);
            if(a.w<=0.0f)continue;
            float4 b=SPRITE(i+1);
            if(all(max(a.xy,b.xy)+a.w+1.0f>=lo)&&all(min(a.xy,b.xy)-a.w-1.0f<=lo+16.0f))
                bits|=1u<<k;
        }
        MASK(start+w,bits);
    }
