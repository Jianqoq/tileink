// Compare the two sides of an edge to their outside neighbors. Allocation
// depends only on primary visibility, never on the values being averaged.
float ti_detail(uint2 p,uint2 q){
    float4 a=TI_LOAD(primary_hits,p),b=TI_LOAD(primary_hits,q);
    if(TI_LOAD(primary_hits,p+uint2(0,3*settings.region.y)).w<=0)return 0;
    return saturate(1-dot(a.xyz,b.xyz)+abs(a.w-b.w)/max(0.001f,0.05f*a.w));
}
uint ti_budget(uint2 p){
    uint n=settings.features.z;
    if(settings.features.w!=2u || n<2u)return n;
    uint2 other=p^uint2(1,0);
    if(other.x>=settings.region.x)return n;
    uint2 step_y=uint2(0,(p.y+1u<settings.region.y)?1u:0u);
    float delta=ti_detail(p,p+step_y)-ti_detail(other,other+step_y);
    if(abs(delta)<0.75f)return n;
    return delta>0?n+n/2u:n-n/2u;
}
