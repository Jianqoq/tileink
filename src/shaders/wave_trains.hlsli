// Bounded wave-train synthesis. Six logarithmic frequency intervals
// per band, 16x16 overlapping tiles per interval. Generate independent
// complex Gaussian carriers **once per tile**, including their temporal
// translation. No trigonometry over a large absolute world coordinate.
float train_random(uint seed){
    return (float(random_bits(seed)>>8u)+0.5f)/16777216.0f;
}
float4 train_tile(uint2 p,Wind cfg){
    uint j=p.y/16u;
    uint band=j/6u;
    float period=wave_size(band);
    float lo=band==0u?0.5f:12.5f;
    float hi=band==0u?12.5f:100.0f;
    float interval=log(hi/lo)/6.0f;
    uint seed=4u*(p.y*16u+p.x);
    float k=(6.2831853f/period)*lo*exp(interval*(float(j%6u)+0.2f+0.6f*train_random(seed)));
    // Cosine squared spreading by inversion of its CDF.
    float target=3.14159265f*(train_random(seed+1u)-0.5f);
    float a=target*0.6f;
    for(int i=0;i<3;i++)a-=(a+0.5f*sin(2.0f*a)-target)/max(0.05f,1.0f+cos(2.0f*a));
    float2 axis=cmul(cfg.spectrum.zw,float2(cos(a),sin(a)));
    float omega=sqrt(9.81f*k);
    float peak=cfg.spectrum.y;
    float delta=(omega-peak)/(peak*(omega<peak?0.07f:0.09f));
    float gamma=pow(3.3f,exp(-0.5f*delta*delta));
    // Integral of the wind spectrum over this logarithmic bin.
    float variance=cfg.spectrum.x*0.5f*interval*gamma*exp(-1.25f*pow(peak/omega,4.0f))/(k*k);
    float amplitude=sqrt(max(0.0f,-2.0f*variance*log(train_random(seed+2u))));
    float phase=6.2831853f*train_random(seed+3u)-(omega+k*dot(axis,cfg.flow.xy))*cfg.state.x;
    return float4(axis*(k*period/16.0f),amplitude*float2(cos(phase),sin(phase)));
}
float4 dynamic_trains(IMAGE tiles,uint2 p,Wind cfg){
    uint band=p.y/256u;
    float2 st=float2(p&255u)/16.0f;
    int2 base=int2(floor(st));
    float2 f=st-floor(st);
    float2 u=f*f*(3.0f-2.0f*f);
    float2 energy=u*u+(1.0f-u)*(1.0f-u);
    float norm=rsqrt(energy.x*energy.y);
    float level=0.0f;
    float2 offset=float2(0,0);
    for(int i=0;i<6;i++){
        float2 field=float2(0,0);
        float2 direction=float2(0,0);
        for(int j=0;j<4;j++){
            int2 corner=int2(j&1,j>>1);
            int2 id=((base+corner)&int2(15,15))+int2(0,16*(int(band)*6+i));
            float4 t=FETCH(tiles,id);
            float w=(corner.x==0?1.0f-u.x:u.x)*(corner.y==0?1.0f-u.y:u.y);
            float phase=dot(f-float2(corner),t.xy);
            field+=w*cmul(t.zw,float2(cos(phase),sin(phase)));
            direction+=w*t.xy;
        }
        // The norm drives a soft-limited rolling radius. The quadrature
        // component gives the horizontal displacement of the trochoid.
        field*=norm;
        float k=length(direction)*16.0f/wave_size(band);
        float steepness=cfg.state.y*k*length(field);
        level+=field.x;
        offset-=normalize(direction)*field.y*cfg.state.y*rsqrt(1.0f+4.0f*steepness*steepness);
    }
    return float4(level,0,offset);
}
