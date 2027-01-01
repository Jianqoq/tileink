#if HY_REAR_TRANSMISSION || (HY_OPTICS && HY_SAMPLES && HY_LOCAL_SAMPLES)
// The light table stores each page's local CDF and a prefix over pages.
// An emissive instance occupies consecutive keys, possibly across pages.
uint hy_light_prefix(uint end) {
    if(end==0u)return 0u;
    uint last=end-1u;
    uint page=last/1024u;
    uint before=page==0u?0u:uint(TI_LOAD(light_distribution,uint2(page-1u,1)).w);
    return before+uint(TI_LOAD(light_distribution,ti_power_at(last)).w);
}

uint hy_sample_light_range(uint2 range,uint before,uint mass,float u) {
    uint ticket=before+min(uint(u*float(mass)),mass-1u);
    uint first=range.x,last=range.x+range.y-1u;
    [loop]while(first<last) {
        uint mid=(first+last)/2u;
        if(ticket<hy_light_prefix(mid+1u))last=mid;
        else first=mid+1u;
    }
    return first;
}

#endif

#if (HY_OPTICS || HY_REAR_TRANSMISSION) && HY_SAMPLES && HY_LOCAL_SAMPLES
// Single-sample MIS (Veach and Guibas, S4 in the research credits).
// Use the static power PDF to partition the integral. The original proposal
// still carries the correction for directional resampling in its weight.
float4 hy_optical_light(float3 position,float4 global,uint seed,uint count) {
    uint globalKey=uint(max(1.f,global.x))-1u;
    uint2 localRange=0,globalRange=0;
    float localWeight=0,globalWeight=0,total=0;
    uint coin=hy_hash(seed^0x7b4ac9f1u);
    [loop]for(uint i=0u;i<count;++i) {
        float4 sphere=asfloat(TI_RAW(hy_local_table()+1u+2u*i));
        float3 delta=position-sphere.xyz;
        float distanceInRadiusSquared=dot(delta,delta)*sphere.w;
        // The volume radius encodes projected area and source/sky contrast
        // times 8/pi. Undo that scale and estimate the incident flux with
        // inverse-square falloff (PBRT Light Sampling, S5). Bound the proxy
        // inside the source. The actual draw still uses its exact PDF.
        float weight=saturate(2-2*distanceInRadiusSquared)/max(0.125f,8.f*distanceInRadiusSquared);
        if(weight<=0)continue;
        uint2 range=hy_local_key(i).yz;
        total+=weight;
        if(hy_next(coin)*total<weight) {
            localRange=range;
            localWeight=weight;
        }
        if(global.x>0 && globalKey>=range.x && globalKey-range.x<range.y) {
            globalRange=range;
            globalWeight=weight;
        }
    }
    if(total<=0)return global;

    // Keep the same defensive global share as the directional proposal pool.
    float fraction=min(0.75f,total/(1.f+total));
    bool local=hy_next(coin)<fraction;
    if(!local && globalWeight==0) {
        global.w/=1-fraction;
        return global;
    }

    uint2 range=local?localRange:globalRange;
    uint before=hy_light_prefix(range.x);
    uint mass=hy_light_prefix(range.x+range.y)-before;
    // Every active source has at least one ticket.
    uint key=local?hy_sample_light_range(range,before,mass,hy_next(coin)):globalKey;
    float tickets=TI_LOAD(light_distribution,ti_power_at(key)).z;
    float globalPdf=tickets/float(ti_at_total(light_distribution,settings.region.z));
    float localPdf=(local?localWeight:globalWeight)*tickets/(float(mass)*total);
    float partition=(1-fraction)*globalPdf+fraction*localPdf;
    float invPdf=(local?1.f:global.w*globalPdf)/partition;
    return float4(float(key+1u),local?hy_draw(coin):global.yz,invPdf);
}
#endif
