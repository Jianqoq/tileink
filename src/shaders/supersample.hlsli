if(any(p>=params.size.xy))return;
uint scale=params.size.z;
float4 sum=float4(0,0,0,0);
for(uint y=0;y<scale;y++)for(uint x=0;x<scale;x++){
    uint2 q=p*scale+uint2(x,y);
    float4 s=READ(q);
    float3 c=saturate(s.rgb/max(s.a,1e-6f));
    for(int k=0;k<3;k++)c[k]=c[k]<=0.04045f?c[k]/12.92f:pow((c[k]+0.055f)/1.055f,2.4f);
    sum+=float4(c*s.a,s.a);
}
float3 rgb=sum.rgb/max(1e-6f,sum.a);
for(int k=0;k<3;k++)rgb[k]=rgb[k]<=0.0031308f?12.92f*rgb[k]:1.055f*pow(rgb[k],1.0f/2.4f)-0.055f;
float alpha=sum.a/float(scale*scale);
float4 result=float4(rgb*alpha,alpha);
WRITE(result);
