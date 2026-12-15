// Three disjoint wave-number bands with 256² complex samples each.
// Each coefficient carries height and two horizontal displacements packed
// into two complex transforms. No FFT normalization is needed: the initial
// amplitude is already weighted by the area of its spectral bin.
struct Wind {
    float4 spectrum; float4 state;
    float4 grid; float4 flow; float4 exposure;
    float4 banks[8]; float4 boats[4]; float4 contacts[8];
};
float wave_size(uint band){return band==0u?256.0f:(band==1u?32.0f:4.0f);}
uint random_bits(uint seed){
    seed^=seed>>16u;seed*=0x7feb352du;seed^=seed>>15u;
    seed*=0x846ca68bu;return seed^(seed>>16u);
}
float2 coefficient(int2 index,uint band,Wind cfg){
    float dk=6.28318530718f/wave_size(band);
    float k=length(float2(index))*dk;
    float cosine=max(0.0f,dot(normalize(float2(index)),cfg.spectrum.zw));
    float omega=sqrt(9.81f*k);
    float peak=cfg.spectrum.y;
    float sigma=omega<=peak?0.07f:0.09f;
    float gap=(omega-peak)/(sigma*peak);
    float gamma=pow(3.3f,exp(-0.5f*gap*gap));
    float spec=cfg.spectrum.x*96.2361f*exp(-1.25f*pow(peak/omega,4.0f))*gamma/pow(omega,5.0f);
    // Convert S(omega) d-omega to S(kx,kz) d-kx d-kz. Normalized
    // cosine-squared spreading integrates to unity on the forward half-plane.
    float variance=spec*(0.5f*omega/(k*k))*0.6366197724f*cosine*cosine*dk*dk;
    uint seed=uint(index.x+128)+256u*uint(index.y+128)+65536u*band;
    float u=(float(random_bits(seed*2u)>>8u)+0.5f)/16777216.0f;
    float angle=6.28318530718f*float(random_bits(seed*2u+1u)>>8u)/16777216.0f;
    return 0.5f*sqrt(max(0.0f,-2.0f*variance*log(u)))*float2(cos(angle),sin(angle));
}
float2 cmul(float2 a,float2 b){return float2(a.x*b.x-a.y*b.y,a.y*b.x+a.x*b.y);}
float4 waves(uint2 p,Wind cfg){
    uint band=p.y/256u;
    int2 index=int2((p+128u)&255u)-128;
    float k=length(float2(index));
    if(k>100.0f||k<=(band==0u?0.0f:12.5f))return float4(0,0,0,0);
    float omega=sqrt(9.81f*6.28318530718f*k/wave_size(band));
    float phase=omega*cfg.state.x;
    float2 t=float2(cos(phase),-sin(phase));
    float2 h=cmul(coefficient(index,band,cfg),t)+cmul(coefficient(-index,band,cfg),t)*float2(1,-1);
    float2 dir=float2(index)*(cfg.state.y/k);
    return float4(h,cmul(h,float2(-dir.y,dir.x)));
}
float3 displacement(IMAGE field,int2 p,int offset){
    int2 id=(p&int2(255,255))+int2(0,offset);
    // The real height is in X and its imaginary residual in Y. The
    // packed complex horizontal displacement occupies Z and W.
    return FETCH(field,id).zxw;
}
float4 surface_wave(IMAGE field,uint2 p){
    uint band=p.y/256u;
    int offset=int(band*256u);
    int2 q=int2(p);
    float inverse=128.0f/wave_size(band);
    float3 dx=(displacement(field,q+int2(1,0),offset)-displacement(field,q-int2(1,0),offset))*inverse;
    float3 dz=(displacement(field,q+int2(0,1),offset)-displacement(field,q-int2(0,1),offset))*inverse;
    float3 n=cross(dz+float3(0,0,1),dx+float3(1,0,0));
    // The vertical component is the Jacobian determinant of the deformed
    // horizontal surface. Folds and compressed crests develop whitecaps.
    float4 d=FETCH(field,p);
    float2 slope=-n.xz/max(0.2f,n.y);
    return float4(d.x-dot(d.zw,slope),slope,n.y);
}
