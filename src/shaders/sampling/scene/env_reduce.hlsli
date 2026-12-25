uint side=settings.options.x;
if(any(p>=side))return;
uint2 corner=ti_env_origin(2u*side)+2u*p;
float4 a=dst[corner]*0.25f+dst[corner+uint2(1,0)]*0.25f;
float4 b=dst[corner+uint2(0,1)]*0.25f+dst[corner+1u]*0.25f;
TI_STORE(ti_env_origin(side)+p,a+b);
}
