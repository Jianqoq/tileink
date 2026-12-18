// One spatial gather, three independent weights. Do not filter direct
// lighting, emission, the background, or across instance silhouettes.
if(any(p>=settings.region.xy))return;
uint2 row=uint2(0,settings.region.y);
float4 base=TI_LOAD(unfiltered,p);
float4 c=TI_LOAD(primary_hits,p);
if(base.w<1 || TI_LOAD(primary_hits,p+3u*row).w<=0){
    TI_STORE(p,base);
    return;
}
float id=TI_LOAD(primary_hits,p+row).x;
float4 gi=TI_LOAD(layers,p);
float4 refl=TI_LOAD(layers,p+row);
float4 trans=TI_LOAD(layers,p+2u*row);
float3 sum0=gi.rgb,sum1=refl.rgb,sum2=trans.rgb;
float3 weights=1;
float3 strength=asfloat(settings.options.xyz);
[loop]for(int y=-1;y<=1;y++){
    [loop]for(int x=-1;x<=1;x++){
        int2 q=int2(p)+int2(x,y);
        if((x==0 && y==0)||any(q<0)||any(q>=int2(settings.region.xy)))continue;
        float4 n=TI_LOAD(primary_hits,q);
        float slope=saturate(dot(n.xyz,c.xyz));
        float dz=abs(n.w-c.w)/max(c.w,1e-5f);
        if(slope<0.95f || dz>0.03f || TI_LOAD(primary_hits,q+row).x!=id ||
           TI_LOAD(primary_hits,q+3u*row).w<=0 || TI_LOAD(unfiltered,q).w<1)continue;
        float4 a=TI_LOAD(layers,q);
        float4 b=TI_LOAD(layers,q+row);
        float4 d=TI_LOAD(layers,q+2u*row);
        float support=(x*y==0?0.65f:0.4f)*exp2(-90*dz-48*(1-slope));
        float3 w=support*exp2(-float3(14,24,32)*abs(float3(a.w-gi.w,b.w-refl.w,d.w-trans.w)));
        // Suppress broad blurring on glossy normals and glass interfaces.
        w.yz*=exp2(-300*(1-slope))*lerp(0.25f,1.0f,saturate(refl.w*2));
        if(trans.w<=0 || d.w<=0)w.z=0;
        if(gi.w<=0 || a.w<=0)w.x=0;
        sum0+=w.x*a.rgb;
        sum1+=w.y*b.rgb;
        sum2+=w.z*d.rgb;
        weights+=w;
    }
}
base.rgb+=lerp(gi.rgb,sum0/weights.x,strength.x)+lerp(refl.rgb,sum1/weights.y,strength.y)
    +lerp(trans.rgb,sum2/weights.z,strength.z);
TI_STORE(p,base);
}
