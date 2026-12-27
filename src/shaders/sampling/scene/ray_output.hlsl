// Keep linear radiance until reconstruction has consumed the full HDR range.
#ifdef HISTOGRAM_EXPOSURE
Texture2D<float4> gain:register(t0);
#elif defined(AUTO_EXPOSURE)
Texture2D<float> gain:register(t0);
#else
cbuffer Params:register(b0){float4 settings;};
#endif
#ifdef HABLE
// John Hable's filmic rational curve, with the black offset folded
// into the numerator so that black stays exactly zero.
float3 film(float3 v){
    return v*(v*(0.22*29.0/30.0)+0.02)/(v*(0.22*v+0.30)+0.06);
}
#endif
Texture2D<float4> source:register(t1);
#ifdef __spirv__
[[vk::image_format("rgba8")]]
#endif
RWTexture2D<float4> display:register(u2);
float3 display_color(float3 rgb){
    float3 c=clamp(rgb,0,65504);
#ifdef HISTOGRAM_EXPOSURE
    c*=gain[uint2(0,0)].x;
#elif defined(AUTO_EXPOSURE)
    c*=gain[uint2(0,0)];
#else
    c*=exp2(settings.x);
#endif
#ifdef HABLE
    c=saturate(film(c*2.0)/film(5.1));
#else
    c=saturate((c*(2.51*c+0.03))/(c*(2.43*c+0.59)+0.14));
#endif
    return lerp(12.92*c,1.055*pow(c,1.0/2.4)-0.055,step(0.0031308,c));
}

#ifdef REFERENCE_PREVIEW
Texture2D<float4> referenceFilm:register(t3);
cbuffer Comparison:register(b4){uint4 roi;uint mode;uint divider;float ceiling;uint sampleCount;};
// Display-referred RGB MAE, linear scale. Black, blue, cyan, yellow, red.
float3 heat_color(float t){
    float3 blue=float3(0.12,0.27,0.95), cyan=float3(0.01,0.87,0.88);
    float3 yellow=float3(1,0.87,0.15), red=float3(1,0.14,0.06);
    float s=saturate(t)*4;
    return s<2 ? (s<1 ? blue*s : lerp(blue,cyan,s-1))
               : (s<3 ? lerp(cyan,yellow,s-2) : lerp(yellow,red,s-3));
}
#endif

[numthreads(8,8,1)]
void main(uint2 p:SV_DispatchThreadID){
    uint w,h;source.GetDimensions(w,h);
    if(p.x>=w || p.y>=h)return;
    float3 color=display_color(source[p].rgb);
#ifdef REFERENCE_PREVIEW
    uint2 q=p-roi.xy;
    if(all(q<roi.zw) && (mode!=0u || q.x>=divider)){
        float4 film=referenceFilm[q];
        float3 refColor=display_color(film.rgb);
        color=mode==2u ? heat_color(dot(abs(color-refColor),float3(1,1,1))/(3*ceiling)) : refColor;
        if(mode>=3u){
            uint n=sampleCount;
            float y=dot(film.rgb,float3(0.2126,0.7152,0.0722));
            float sem=sqrt(max(0,film.a)/max(1.0,float(n)*(float(n)-1)));
            bool known=n>=2u && y>0;
            float ratio=sem/max(y*ceiling,1e-30);
            float confidence=known?saturate(n/32.0)/(1+ratio*ratio):0;
            color=heat_color(mode==3u?(known?ratio:1.0):1-confidence);
        }
        // Invalid paths must remain conspicuous and cannot converge.
        if(film.a<0)color=float3(1,0,1);
    }
#endif
    display[p]=float4(color,1);
}
