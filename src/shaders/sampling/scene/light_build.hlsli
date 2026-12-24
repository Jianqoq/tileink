// One workgroup per changed page. Infinite and finite lights use
// different power units, so normalize their populations separately.
uint page=p.x/8u;
#if TI_REFIT
page=raw_data.Load(4u*page);
#endif
float2 sum=0;
for(uint i=lane;i<settings.region.z;i+=64u){
    uint key=page*1024u+i;
    float2 power=0;
    if(key<settings.region.x){
        float kind=TI_LOAD(emitters,ti_emitter_at(key,0)).w;
        float flux=ti_flux(emitters,key);
        power=kind>0 && kind<6?float2(flux,0):float2(0,flux);
    }
    TI_STORE(ti_power_at(key),float4(power,0,0));
    sum+=power;
}
lanes[lane]=float4(sum,0,0);
TI_BARRIER;
for(uint stride=32;stride>0;stride/=2u){
    if(lane<stride)lanes[lane]+=lanes[lane+stride];
    TI_BARRIER;
}
if(lane==0)TI_STORE(uint2(page,1),lanes[0]);
}
