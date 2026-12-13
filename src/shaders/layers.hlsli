// Both inputs are linear, premultiplied scene radiance. Tone mapping and
// display encoding happen once, after all visible layers have been combined.
float4 layer_over(float4 front,float4 back){
    return front+back*(1.0f-front.a);
}
float4 layer_display(float4 rgba,bool unlit,float exposure){
    if(rgba.a<=0.0f)return float4(0,0,0,0);
    float3 c=rgba.rgb/rgba.a;
    if(!unlit){
        float3 x=min(c*exposure,64.0f);
        c=saturate((x*(2.51f*x+0.03f))/(x*(2.43f*x+0.59f)+0.14f));
    }
    float3 high=1.055f*pow(c,float3(1,1,1)/2.4f)-0.055f;
    float3 rgb=MIX(12.92f*c,high,step(float3(1,1,1)*0.0031308f,c));
    return float4(rgb*rgba.a,rgba.a);
}
