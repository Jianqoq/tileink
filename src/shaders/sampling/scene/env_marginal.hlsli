if(any(p!=0u))return;
uint width=settings.region.x;
float sum=0;
for(uint y=0u;y<settings.region.y;y++){
    uint2 at=uint2(width,y);
    float4 row=dst[at];
    sum+=row.z;
    TI_STORE(at,float4(row.x,row.y,sum,settings.rules.x));
}
}
