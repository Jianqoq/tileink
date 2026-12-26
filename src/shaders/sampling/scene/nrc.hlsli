// Pick a diffuse receiver before NEE. Its own emission is already in
// the prefix, and the network learns its non-emissive outgoing radiance.
// The remaining paths (including all training pixels) keep normal MIS.
bool ti_nrc_stop(uint2 p, uint bounce, TiHit hit, TiLobes l, float3 view,
                 float4 m[16], float3 beta, float3 prefix){
    if(bounce==0u || bounce>=settings.features.y || m[8].z>0 || m[8].w>0 ||
       l.diffuse<=0 || l.glass>0 || l.coat>0 || l.back>0 ||
       !all(beta>1e-5f) || !all(isfinite(beta))) return false;
    float rough=sqrt(sqrt(l.alpha.x*l.alpha.y));
    if(rough<0.25f)return false;
    uint2 cell=p/8u;
    bool train=all(p==ti_nrc_seed(cell,settings.region.xy,settings.region.w));
    uint2 row=uint2(0,settings.region.y);
    // The measured suffix includes any deeper bounces on this path.
    if(train){
        if(bounce>1u && nrc_records[p].w<0)return false;
        nrc_records[cell+3*row]=float4(prefix,1);
    }
    float3 base=saturate(m[0].rgb);
    float metal=saturate(m[1].x);
    float r=(1-l.eta)/(1+l.eta);
    float3 f0=lerp(r*r*saturate(m[4].rgb*m[4].w),base,metal);
    nrc_records[p]=float4(hit.position,train?-rough:rough);
    nrc_records[p+row]=float4(ti_nrc_dir(l.n),ti_nrc_dir(view),
                              ti_nrc_rgb(base*(1-metal)),ti_nrc_rgb(f0));
    nrc_records[p+2*row]=float4(beta,hit.t);
    return !train;
}
