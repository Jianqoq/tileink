uint height=(settings.region.y+1u)/2u;
if(p.x>=settings.region.x || p.y>=height)return;
uint n=settings.region.x*settings.region.y;
uint2 row=uint2(0,height);
uint slot=guide_slots.Load(16*(p.x+p.y*settings.region.x));
float4 tag=0,lobe=0;
if(settings.options.y!=0){
    tag=TI_LOAD(prior_table,p);
    lobe=TI_LOAD(prior_table,p+row)*(0.92f*0.92f);
    if(lobe.w<1e-5f)lobe=0;
}
if(slot>0){
    uint i=(slot-1+n-ti_pcg(settings.region.w)%n)%n;
    uint2 q=uint2(i%settings.region.x,i/settings.region.x);
    float4 fresh=ti_world_tag(TI_LOAD(guide_hits,q+uint2(0,3*settings.region.y)).xyz,uint(TI_LOAD(guide_hits,q+uint2(0,settings.region.y)).x),settings.options.x!=0u);
    float4 v=TI_LOAD(guide_in,q);
    if(any(tag!=fresh) || dot(lobe.xyz,v.xyz)<0)lobe=0;
    tag=fresh;
    lobe+=sqrt(v.w)*float4(v.xyz,1);
}
TI_STORE(p,tag);
dst[p+row]=lobe;
}
