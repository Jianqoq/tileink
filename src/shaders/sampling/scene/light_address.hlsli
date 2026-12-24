// Row 0 holds total power, row 1 the page CDF. Source slots never move.
uint2 ti_power_at(uint key){return uint2(key%1024u,2u+key/1024u);}
float ti_at_prior(float2 flux,float2 total){
    float2 q=flux/max(total,1e-30f);
    return (q.x+q.y)/float(max(1u,uint(total.x>0)+uint(total.y>0)));
}
uint ti_at_tickets(float q,uint count){
    uint budget=min(count*16u,3145728u);
    return 1u+min(262143u,uint(saturate(q*0.5f)*float(budget-count)));
}
uint2 ti_emitter_at(uint key,uint plane){return uint2(key%1024u,(key/1024u)*5u+plane);}

// The same world cell maps to the same slot until it leaves the level.
int3 ti_origin(float3 eye,float pitch,uint3 dims){return int3(floor(eye/pitch))-int3(dims/2u);}
int3 ti_wrap_cell(int3 cell,uint3 dims){
    int3 d=int3(dims);
    return (cell%d+d)%d;
}
