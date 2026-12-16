// One group validates up to 4096 entries. A second dispatch is sufficient
// for the maximum of 2^24 cells. The flag lives on the device.
uint group=p.x/8u;
uint width=settings.region.x;
uint end=min((group+1u)*4096u,width*settings.region.y);
uint valid=1u;
for(uint i=group*4096u+lane;i<end;i+=64u){
    float4 v=TI_LOAD(table_data,uint2(i%width,i/width));
    if(v.w<=0.0f||!all(isfinite(v)))valid=0u;
}
flags[lane]=valid;
TI_BARRIER;
for(uint n=32u;n>0u;n>>=1u){
    if(lane<n)flags[lane]&=flags[lane+n];
    TI_BARRIER;
}
if(lane==0u)TI_STORE(uint2(group,0),float4(0,0,0,flags[0]!=0u?1.0f:-1.0f));
}
