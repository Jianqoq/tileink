// A row job integrates luminance over the latitude band. The product
// form avoids subtracting almost equal cosines near a pole.
if(p.x!=0u || p.y>=settings.region.y)return;
uint width=settings.region.x;
float pitch=3.141592654f/float(settings.region.y);
float band=2.0f*sin(0.5f*pitch)*sin((float(p.y)+0.5f)*pitch);
float sum=0.0f;
for(uint x=0u;x<width;x++){
    float3 rgb=TI_LOAD(radiance,uint2(x,p.y)).xyz;
    float Y=ti_luma(rgb/settings.rules.x);
    // Only the CDF changes. Draw and MIS lookup both use its differences.
    if(settings.rules.y>0)Y*=lerp(1.0f,Y*settings.rules.y,0.25f);
    sum+=Y;
    TI_STORE(uint2(x,p.y),float4(rgb,sum));
}
TI_STORE(uint2(width,p.y),float4(sum,band,sum*band,0));
}
