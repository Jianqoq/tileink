if(any(p!=0u))return;
uint width=settings.region.x;
float sum=0;
for(uint y=0u;y<settings.region.y;y++){
    uint2 at=uint2(width,y);
    float4 row=dst[at];
    sum+=row.z;
    TI_STORE(at,float4(row.x,row.y,sum,settings.rules.x));
}
// At an exact CDF boundary the original binary search chooses the next
// non-empty interval. Include that interval at both ends of each bucket.
// Leave the final row's scale intact for the emitter power estimate.
uint last=settings.region.y-1u;
uint bins=settings.options.x;
uint lower=0u;
for(uint b=0u;b<min(last,bins);b++){
    uint2 at=uint2(width,b);
    float4 row=dst[at];
    float edge=(float(b+1u)/float(bins))*sum;
    uint upper=lower;
    while(upper<last && dst[uint2(width,upper)].z<=edge)upper++;
    if(b+1u==last)upper=last;
    TI_STORE(at,float4(row.xyz,TI_FLOAT(0x40000000u|lower|(upper<<14u))));
    lower=upper;
}
}
