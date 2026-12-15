// Premultiplied linear color. Encode once after all visible layers.
float4 layer_over(float4 front,float4 back){
    return front+back*(1.0f-front.a);
}
float4 layer_display(float4 rgba){
    if(rgba.a<=0.0f)return float4(0,0,0,0);
    float3 c=saturate(rgba.rgb/rgba.a);
    float3 high=1.055f*pow(c,float3(1,1,1)/2.4f)-0.055f;
    float3 rgb=MIX(12.92f*c,high,step(float3(1,1,1)*0.0031308f,c));
    return float4(rgb*rgba.a,rgba.a);
}
