if(any(p>=settings.region.xy))return;
TiReceiver r=ti_receiver(p);
uint2 row=uint2(0,settings.region.y);
#if TI_STAGE==1
bool output_rgb=settings.features.z==0u;
#else
uint pass=settings.features.w;
bool output_rgb=pass+1u==settings.features.z;
#endif
if(TI_LOAD(receivers,p+3u*row).w<=0.0f || settings.region.z==0u){
    ti_publish_light(r,(TiSample)0,output_rgb);
    return;
}
#if TI_STAGE==1
uint2 prior=0;
bool valid=settings.features.w!=0u && ti_find_history(r,prior);
TiSample a=ti_initial_light(r,ti_allocate(p,prior,valid));
if(valid){
    TiSample b=ti_read_light(r,prior);
    b.count=min(b.count,ti_confidence_cap(prior));
    a=ti_combine(r,a,b,64u,output_rgb);
}else if(output_rgb)a.rgb=ti_weighted_rgb(a);
ti_publish_light(r,a,output_rgb);
#else
uint idx=p.y*settings.region.x+p.x;
int2 partner=ti_light_neighbor(p,idx,pass);
bool exchange=all(partner>=0)&&all(partner<int2(settings.region.xy))&&any(partner!=int2(p));
TiReceiver neighbor=(TiReceiver)0;
if(exchange){
    neighbor=ti_receiver(uint2(partner));
    exchange=ti_compatible(r.surface,neighbor.surface,uint2(r.face.x,neighbor.face.x),float2(0.1f,0.9f));
}
#if TI_EXTRA
// Matching is an involution. Exactly one thread writes the two records.
if(exchange && neighbor.pixel.y*settings.region.x+neighbor.pixel.x<idx)return;
#endif
TiSample a=ti_read_light(r,p);
if(exchange){
    TiSample b=ti_read_light(r,neighbor.pixel);
    a=ti_combine(r,a,b,65u+pass,output_rgb);
#if TI_EXTRA
    TiSample x=ti_read_light(neighbor,neighbor.pixel);
    TiSample y=ti_read_light(neighbor,p);
    ti_publish_light(neighbor,ti_combine(neighbor,x,y,65u+pass,output_rgb),output_rgb);
#endif
}else if(output_rgb)a.rgb=ti_weighted_rgb(a);
ti_publish_light(r,a,output_rgb);
#endif
}
