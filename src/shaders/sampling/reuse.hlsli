// Handle zero-target candidates without dropping their multiplicity.
// The selected handle can address any application-owned payload.
struct TiReservoir{uint handle;uint count;float target;float sum;};
TiReservoir ti_empty(){
    TiReservoir r;
    r.handle=0u;r.count=0u;r.target=0.0f;r.sum=0.0f;
    return r;
}
float ti_normalization(TiReservoir r){
    return r.target>0.0f?(r.sum/float(r.count))/r.target:0.0f;
}
TiReservoir ti_add(TiReservoir r,uint id,float target,float w,uint n,float u){
    float sum=r.sum+w;
    if(!(target>=0.0f && w>=0.0f && u>=0.0f && u<1.0f) ||
       n>0xffffffffu-r.count || !isfinite(sum) || !isfinite(target))return r;
    if(u*sum<w){r.handle=id;r.target=target;}
    r.count+=n;
    r.sum=sum;
    return r;
}
TiReservoir ti_offer(TiReservoir r,uint id,float target,float proposal,float u){
    if(!(proposal>0.0f)||!isfinite(proposal))return r;
    return ti_add(r,id,target,target/proposal,1u,u);
}
TiReservoir ti_merge(TiReservoir r,TiReservoir donor,float local_target,uint cap,float u){
    uint n=min(donor.count,cap);
    float w=local_target*ti_normalization(donor)*float(n);
    return ti_add(r,donor.handle,local_target,w,n,u);
}
