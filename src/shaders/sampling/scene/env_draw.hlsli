float3 ti_sky_rotate(float3 v,float3 axis){
    float3 t=2.0f*cross(axis,v);
    return v+settings.sky_rotation.w*t+cross(axis,t);
}
// Invert the row/column CDFs, then sample azimuth and cos(theta)
// uniformly in the texel. The small uniform sphere component retains
// support even if adding a dim texel did not advance a float CDF.
uint2 ti_sky_pick(float2 u){
#if TI_FLAT_SKY
    const uint w=1u,h=1u;
#else
    uint w=settings.sky_extent.x,h=settings.sky_extent.y;
#endif
    const float pi=3.141592654f,uniform_part=0.015625f;
    float total=TI_LOAD(sky,uint2(w,h-1u)).z;
    bool uniform_draw=u.x<uniform_part||total<=0.0f;
    float row_sample=u.y*total;
    uint x=0u,y=0u;
    if(uniform_draw){
        y=min(h-1u,uint(acos(1.0f-2.0f*u.y)*float(h)/pi));
    }else{
        uint hi=h;
#if !TI_FLAT_SKY
        if(settings.sky_extent.z!=0u){
            uint b=min(min(h-2u,settings.sky_extent.z-1u),uint(u.y*float(settings.sky_extent.z)));
            uint span=TI_BITCAST(TI_LOAD(sky,uint2(w,b)).w);
            y=span&16383u;
            hi=1u+((span>>14u)&16383u);
        }
        while(y+1u<hi){
            uint mid=(hi+y)/2u;
            if(TI_LOAD(sky,uint2(w,mid-1u)).z<=row_sample)y=mid;
            else hi=mid;
        }
#endif
    }
    float4 row=TI_LOAD(sky,uint2(w,y));
    float column=(u.x-uniform_part)/(1.0f-uniform_part);
    float col_sample=column*row.x;
    float longitude=total>0.0f?u.x/uniform_part:u.x;
    if(uniform_draw)x=min(w-1u,uint(longitude*float(w)));
    else{
        uint hi=w;
#if !TI_FLAT_SKY
        if(settings.sky_extent.w!=0u){
            uint b=min(settings.sky_extent.w-1u,uint(column*float(settings.sky_extent.w)));
#if TI_DISTANT_PATH
            // Keep the packed CDF interval in registers. Dynamic vector
            // indexing can materialize a local array at each lookup.
            float4 cols=TI_LOAD(sky,uint2(w+1u+b/4u,y));
            float2 pair=(b&2u)?cols.zw:cols.xy;
            uint span=TI_BITCAST((b&1u)?pair.y:pair.x);
#else
            uint span=TI_BITCAST(TI_LOAD(sky,uint2(w+1u+b/4u,y))[b%4u]);
#endif
            x=span&16383u;
            hi=1u+((span>>14u)&16383u);
        }
        while(x+1u<hi){
            uint mid=(hi+x)/2u;
            if(TI_LOAD(sky,uint2(mid-1u,y)).w<=col_sample)x=mid;
            else hi=mid;
        }
#endif
    }
    return uint2(x,y);
}
// A reservoir can revisit a canonical draw many times. Keep u unchanged
// so both the importance and uniform branches replay the same point.
void ti_sky_at(float2 u,uint2 cell,out float3 dir,out float3 rgb,out float pdf){
#if TI_FLAT_SKY
    const uint w=1u,h=1u;
#else
    uint w=settings.sky_extent.x,h=settings.sky_extent.y;
#endif
    const float pi=3.141592654f,uniform_part=0.015625f;
    float total=TI_LOAD(sky,uint2(w,h-1u)).z;
    bool uniform_draw=u.x<uniform_part||total<=0.0f;
    float row_sample=u.y*total;
    uint x=cell.x,y=cell.y;
    float4 row=TI_LOAD(sky,uint2(w,y));
    float prev_y=y>0u?TI_LOAD(sky,uint2(w,y-1u)).z:0.0f;
    float column=(u.x-uniform_part)/(1.0f-uniform_part);
    float col_sample=column*row.x;
    float longitude=total>0.0f?u.x/uniform_part:u.x;
    float4 texel=TI_LOAD(sky,uint2(x,y));
    float prev_x=x>0u?TI_LOAD(sky,uint2(x-1u,y)).w:0.0f;
    float dy=row.z-prev_y,dx=texel.w-prev_x;
    float solid_angle=row.y*2.0f*pi/float(w);
    float cosine=1.0f-2.0f*u.y;
    if(!uniform_draw){
        longitude=(float(x)+saturate((col_sample-prev_x)/max(dx,1e-35f)))/float(w);
        cosine=cos(pi*float(y)/float(h))-row.y*saturate((row_sample-prev_y)/max(dy,1e-35f));
    }
    float radial=sqrt(saturate(1.0f-cosine*cosine));
    float angle=2.0f*pi*longitude;
    dir=ti_sky_rotate(float3(radial*cos(angle),clamp(cosine,-1.0f,1.0f),radial*sin(angle)),settings.sky_rotation.xyz);
    rgb=texel.xyz;
#if TI_FLAT_SKY
    // A single texel covers the sphere. Preserve the original draw and
    // rotation, including rounding at the boundaries of the uniform mix.
    const float importance=0.25f/pi;
#else
    float importance=row.x>0.0f&&total>0.0f?(dy/total)*(dx/row.x)/solid_angle:0.0f;
#endif
#if TI_ORDERED_MATH
    pdf=total>0.0f?mad(uniform_part,0.25f/pi-importance,importance):0.25f/pi;
#else
    pdf=total>0.0f?lerp(importance,0.25f/pi,uniform_part):0.25f/pi;
#endif
}

void ti_sky_sample(float2 u,out float3 dir,out float3 rgb,out float pdf){
    ti_sky_at(u,ti_sky_pick(u),dir,rgb,pdf);
}
