// Stateless NEE-AT for parallel samples, light reservoirs and offline
// paths. Search the same integer proxy ranges used by reverse MIS.
uint ti_at_total(TI_IMAGE table,uint lights){
    return uint(TI_LOAD(table,uint2((lights-1u)/1024u,1)).w);
}
float ti_static_mass(TI_IMAGE table,uint lights,uint key){
    return TI_LOAD(table,ti_power_at(key)).z/float(ti_at_total(table,lights));
}
uint ti_static_find_ticket(TI_IMAGE table,uint lights,uint ticket){
    uint lo=0,hi=(lights-1u)/1024u;
    while(lo<hi){
        uint mid=(lo+hi)/2u;
        if(ticket<uint(TI_LOAD(table,uint2(mid,1)).w))hi=mid;
        else lo=mid+1u;
    }
    if(lo!=0u)ticket-=uint(TI_LOAD(table,uint2(lo-1u,1)).w);
    lo*=1024u;
    hi=min(lo+1024u,lights)-1u;
    while(lo<hi){
        uint mid=(lo+hi)/2u;
        if(ticket<uint(TI_LOAD(table,ti_power_at(mid)).w))hi=mid;
        else lo=mid+1u;
    }
    return lo;
}
// Hybrid can integrate a small prefix separately. Draw in the remaining
// integer ticket range and normalize by its mass (D84). The prefix fits
// in the first table row. Ordinary NEE uses the unchanged full range.
uint ti_static_draw(TI_IMAGE table,uint lights,float xi,out float weight,uint skip=0u){
    uint start=0u;
    if(skip>0u)start=uint(TI_LOAD(table,ti_power_at(skip-1u)).w);
    uint total=ti_at_total(table,lights)-start;
    uint ticket=start+min(total-1u,uint(xi*float(total)));
    uint key=ti_static_find_ticket(table,lights,ticket);
    weight=float(total)/TI_LOAD(table,ti_power_at(key)).z;
    return key;
}
