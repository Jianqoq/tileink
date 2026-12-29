// A row job integrates luminance over the latitude band. The product
// form avoids subtracting almost equal cosines near a pole.
if(p.x!=0u || p.y>=settings.region.y)return;
uint width=settings.region.x;
float pitch=3.141592654f/float(settings.region.y);
float band=2.0f*sin(0.5f*pitch)*sin((float(p.y)+0.5f)*pitch);
float sum=0.0f;
for(uint x=0u;x<width;x++){
#if TI_REWEIGHT_SKY
    // One invocation owns the whole row. RGB survives every CDF change.
    float3 rgb=dst[uint2(x,p.y)].xyz;
#else
    float3 rgb;
#if TI_DAYLIGHT_ROWS
    uint row=p.y-settings.region.z;
    if(p.y>=settings.region.z && row<settings.region.w)
        rgb=TI_LOAD(ambient_rows,uint2(x,row)).xyz;
    else
#endif
        rgb=TI_LOAD(radiance,uint2(x,p.y)).xyz;
#endif
    float Y=ti_luma(rgb/settings.rules.x);
    // Only the CDF changes. Draw and MIS lookup both use its differences.
    if(settings.rules.y>0)Y*=lerp(1.0f,Y*settings.rules.y,0.25f);
    else if(settings.rules.z>0)Y=max(Y-settings.rules.z,0.0f);
    sum+=Y;
    TI_STORE(uint2(x,p.y),float4(rgb,sum));
}
TI_STORE(uint2(width,p.y),float4(sum,band,sum*band,0));
// Scan monotonically, so all the guide intervals together cost at most
// one extra pass over the CDF. The CDF and RGB values are never modified.
uint bins=settings.options.y;
uint lower=0u;
for(uint b=0u;b<bins/4u;b++){
    float4 pack;
    [unroll]for(uint k=0u;k<4u;k++){
        float edge=(float(b*4u+k+1u)/float(bins))*sum;
        uint upper=lower;
        while(upper+1u<width && dst[uint2(upper,p.y)].w<=edge)upper++;
        pack[k]=TI_FLOAT(0x40000000u|lower|(upper<<14u));
        lower=upper;
    }
    TI_STORE(uint2(width+1u+b,p.y),pack);
}
}
