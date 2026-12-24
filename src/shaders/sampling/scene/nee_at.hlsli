// Proposal support is guaranteed by one global proxy per active emitter.
// Reprojection selects one immutable list for the whole path, including
// the complementary BSDF densities and the Local continuation dispatch.
static uint ti_at_list;
static uint ti_at_hit_id;
static const float ti_at_local=0.5f;
void ti_at_load(uint offset){
    ti_at_list=0;
    if(offset!=0u){
        if((nee_prior.Load(offset)>>8)!=0u)ti_at_list=offset;
    }
}
float ti_at_global_mass(uint key){
    return float(nee_output.Load(ti_at_counts()+4u*(key+1u)))/float(nee_output.Load(ti_at_counts()));
}
float ti_at_mass(uint key){
    float q=ti_at_global_mass(key);
    if(ti_at_list==0u)return q;
    uint id=key+1u,lo=0;
    [unroll]for(uint step=64u;step>0u;step/=2u){
        uint packed=nee_prior.Load(ti_at_list+4u*(lo+step));
        if((packed>>8)<=id)lo+=step;
    }
    uint entry=nee_prior.Load(ti_at_list+4u*lo);
    float localMass=(entry>>8)==id?float(entry&255u)/128.0f:0;
    return lerp(q,localMass,ti_at_local);
}
uint ti_at_draw(float2 u,out float weight){
    uint key;
    if(ti_at_list!=0u && u.x<ti_at_local){
        uint entry=nee_prior.Load(ti_at_list+4u*min(127u,uint(u.y*128u)));
        key=(entry>>8)-1u;
        weight=rcp(lerp(ti_at_global_mass(key),float(entry&255u)/128.0f,ti_at_local));
    }else{
        uint total=nee_output.Load(ti_at_counts());
        key=nee_output.Load(ti_at_proxies()+4u*min(total-1u,uint(u.y*float(total))));
        weight=rcp(ti_at_mass(key));
    }
    return key;
}
// Weighted reservoir over the actual visible contributions along this path.
// No extra ray and no prior radiance enters this frame's estimator.
void ti_at_offer(uint2 p,uint event,uint key,float3 value){
    float w=ti_luma(value);
    if(!(w>0 && isfinite(w)))return;
    // Damp dominant global lights so local proposals can discover lamps
    // with a small footprint. Only the learning signal is reweighted.
    if((event&1u)==0u)w*=pow(max(1e-6f,ti_at_global_mass(key)),-0.65f);
    w=min(w,65504.0f);
    uint a=ti_at_pixel(p)+8u;
    uint2 old=nee_output.Load2(a);
    float total=asfloat(old.y)+w;
    if(!isfinite(total))return;
    uint h=ti_pcg(a^ti_pcg(settings.region.w)^ti_pcg(event+0x75a1287bu));
    float u=float(h>>8u)*(1.0f/16777216.0f);
    nee_output.Store2(a,uint2(u*total<w?key+1u:old.x,asuint(total)));
}
