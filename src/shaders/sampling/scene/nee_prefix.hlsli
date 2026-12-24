// An edit changes normalization even for clean pages. Recompute the
// proxy counts from cached flux without rereading their emitter data.
// Ticket sums fit exactly in 24 bits. Binary search and reverse MIS
// therefore agree even across a very bright source and very dim ones.
uint page=p.x/8u;
#if TI_SUM_POWER || TI_SUM_TICKETS
uint count=settings.region.w;
#else
uint count=settings.region.z;
float2 total=dst[uint2(0,0)].xy;
#endif
uint span=(count+63u)/64u;
uint start=lane*span;
uint end=min(start+span,count);
float4 block[16];
float4 sum=0;
for(uint i=start;i<end;i++){
#if TI_SUM_POWER || TI_SUM_TICKETS
    float4 v=dst[uint2(i,1)];
#else
    uint key=page*1024u+i;
    float4 v=dst[ti_power_at(key)];
    v.z=key<settings.region.x?float(ti_at_tickets(ti_at_prior(v.xy,total),settings.region.x)):0;
#endif
    sum+=v;
    v.w=sum.z;
    block[i-start]=v;
}
lanes[lane]=sum;
TI_BARRIER;
for(uint gap=1;gap<64;gap*=2u){
    float4 delta=lane>=gap?lanes[lane-gap]:0;
    TI_BARRIER;
    lanes[lane]+=delta;
    TI_BARRIER;
}
#if TI_SUM_POWER
if(lane==0)TI_STORE(uint2(0,0),lanes[63]);
#else
float offset=lane==0?0:lanes[lane-1u].z;
for(uint j=start;j<end;j++){
    float4 v=block[j-start];
    v.w+=offset;
#if TI_SUM_TICKETS
    TI_STORE(uint2(j,1),v);
#else
    TI_STORE(ti_power_at(page*1024u+j),v);
#endif
}
#if !TI_SUM_TICKETS
if(lane==0)TI_STORE(uint2(page,1),float4(lanes[63].xyz,0));
#endif
#endif
}
