// Two draws conditional on the SAME sampled NEE-AT source. ID probability is
// common to both techniques.
float ti_power(float a,float b){
    float scale=max(a,b);
    if(!(scale>0))return 0;
    float2 ab=float2(a,b)/scale;
#if TI_NEE_FEEDBACK
    return ab.x/(ab.x+ab.y);
#elif TI_ORDERED_MATH
    return ab.x*ab.x/mad(ab.y,ab.y,ab.x*ab.x);
#else
    return ab.x*ab.x/dot(ab,ab);
#endif
}
uint2 ti_sky_pixel(float3 d,uint w,uint h){
#if TI_FLAT_SKY
    return uint2(0,0);
#else
    // Evaluate radiance and MIS in the very same frame used for the draw.
#if TI_ORDERED_MATH
    float3 axis=-settings.sky_rotation.xyz;
    precise float3 t=2.0f*mad(axis.yzx,d.zxy,-axis.zxy*d.yzx);
    precise float3 second=mad(-axis.zxy,t.yzx,axis.yzx*t.zxy);
    d=d+settings.sky_rotation.w*t+second;
#else
    d=ti_sky_rotate(d,-settings.sky_rotation.xyz);
#endif
    const float pi=3.141592654f;
    uint y=min(h-1u,uint(acos(clamp(d.y,-1,1))*float(h)/pi));
    float longitude=any(d.xz!=0)?atan2(d.z,d.x):0;
    uint x=min(w-1u,uint(frac(longitude/(2*pi))*float(w)));
    return uint2(x,y);
#endif
}
float ti_sky_density(float3 d){
#if TI_FLAT_SKY
    return 0.25f/3.141592654f;
#else
    uint w=settings.sky_extent.x,h=settings.sky_extent.y;
    const float pi=3.141592654f;
    uint2 ij=ti_sky_pixel(d,w,h);
    uint x=ij.x,y=ij.y;
    float4 row=TI_LOAD(sky,uint2(w,y));
    float total=TI_LOAD(sky,uint2(w,h-1u)).z;
    float dy=row.z-(y>0?TI_LOAD(sky,uint2(w,y-1u)).z:0);
    float dx=TI_LOAD(sky,uint2(x,y)).w-(x>0?TI_LOAD(sky,uint2(x-1u,y)).w:0);
    float imp=total>0 && row.x>0?(dy/total)*(dx/row.x)*float(w)/(row.y*2*pi):0;
#if TI_ORDERED_MATH
    return total>0?mad(0.015625f,0.25f/pi-imp,imp):0.25f/pi;
#else
    return total>0?lerp(imp,0.25f/pi,0.015625f):0.25f/pi;
#endif
#endif
}
