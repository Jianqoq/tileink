// The old bank may have a different number of emitters and different
// aligned triangle runs. Keep pixel metadata, discard removed emitters
// and rebuild the prior local proposal with one valid key per run.
RWByteAddressBuffer records:register(u1);
ByteAddressBuffer history:register(t2);
ByteAddressBuffer mapping:register(t3);
[numthreads(8,8,1)]
void nee_remap(uint2 p:SV_DispatchThreadID){
    if(any(p>=extent))return;
    uint addr=ti_at_pixel(p);
    uint4 pixelVote=history.Load4(addr);
    uint before=mapping.Load(0);
    uint key=pixelVote.z&~TI_AT_FAR;
    uint mapped=0u;
    if(key!=0u && key<=before)mapped=mapping.Load(4u*key);
    pixelVote.z=mapped==0u?0u:mapped|(pixelVote.z&TI_AT_FAR);
    if(mapped==0u)pixelVote.w=0u;
    records.Store4(addr,pixelVote);

    uint lane=p.y*extent.x+p.x;
    if(lane==0u){
        records.Store(ti_at_counts(),lights);
        records.Store(ti_at_bins(),0u);
    }
    for(uint i=lane;i<lights;i+=extent.x*extent.y){
        uint oldKey=mapping.Load(4u*(1u+before+i));
        uint tag=0u;
        if(oldKey!=0u)tag=history.Load(ti_at_signatures_for(before)+4u*(oldKey-1u));
        records.Store(ti_at_signatures()+4u*i,tag);
        records.Store(ti_at_counts()+4u*(i+1u),1u);
        records.Store(ti_at_bins()+4u*(i+1u),0u);
        records.Store(ti_at_proxies()+4u*i,ti_at_run(i,1u));
    }
}
