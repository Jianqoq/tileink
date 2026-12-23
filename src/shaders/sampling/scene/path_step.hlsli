// Each dispatch owns one surface event. Terminated paths remain in the
// result atlas and never enter the next queue. No color accumulation.
uint bounce=settings.features.x;
if(bounce==0u){
    if(any(p>=settings.region.xy))return;
}else if(!ti_pop(p,lane))return;
uint index=p.x+p.y*settings.region.x;
TiPath state=ti_load_path(index,p,bounce);
TiHit hit=state.hit;
float4 m[16],uv;
uint status=0;
TiInterface boundary=(TiInterface)0;
TiScatter pick=(TiScatter)0;
TiPair pair=(TiPair)0;
float survival=1,reverse_pdf=0;
TiPath next=state;
uint3 domains=asuint(settings.gates.xyz);
if(hit.t<0){
    [unroll]for(uint j=0;j<12;j++)TI_STORE(p+uint2(j%3,j/3)*settings.region.xy,float4(0,0,0,0));
    return;
}
float3 dn[2];
if(!ti_path_material(hit,state.view,state.cone.x,state.footprint,dn,m,uv))status=5u;
else if(bounce==0u && m[8].w>0 && !ti_interior(state.media,hit.position,state.view,uint2(hit.obj,hit.prim)))status=6u;
else{
    next.media=state.media;
    boundary=ti_surface_boundary(state.media,hit.obj,m[14].z>0,max(m[3].z,1.0f),m[8].w>0,m[1].w);
    TiLobes l=ti_material_lobes(m,hit.normal,state.view,boundary);
    pick=ti_sample_bsdf(l,hit.normal,state.view,ti_path_random(p,domains.y),ti_path_random(p,domains.x));
    reverse_pdf=ti_reverse(m,boundary,hit.normal,state.view,pick);
    pair=ti_pair(hit,l,state.view,pick,p,bounce,settings.options.w);
    if(pick.pdf<=0)status=2u;
    else if(bounce==settings.features.y)status=1u;
    else if(pick.through!=0u && !ti_cross(next.media,boundary,hit.obj))status=6u;
    else{
        if(bounce>=settings.features.z)survival=asfloat(settings.features.w);
        if(survival<1 && ti_path_random(p,domains.z).x>=survival)status=3u;
        else if(!ti_closest_from(ti_scatter_origin(hit,pick.through!=0u,m[8].w>0,state.view,bounce>0u && state.media.depth>0u),
                pick.dir,0,3.402823466e38f,255u,uint2(hit.obj,hit.prim),next.hit))status=4u;
        else{
            float eta=pick.through!=0u && l.thin==0u?l.eta:1;
            next.cone=ti_advance_cone(state.cone,next.hit.t,pick.spread,eta);
            next.footprint=ti_scattered_frame(state.footprint,state.view,l,dn,pick,next.hit);
            next.log_pdf+=log2(pick.pdf)+log2(survival);
            next.survival*=survival;
            next.atoms|=pick.delta<<bounce;
            next.view=-pick.dir;
            ti_save(index,next);
            ti_append(index,next.hit);
        }
    }
}
uint2 sz=settings.region.xy;
TI_STORE(p,float4(hit.position,float(status)));
TI_STORE(p+uint2(1,0)*sz,float4(pick.dir,pick.pdf));
TI_STORE(p+uint2(2,0)*sz,float4(m[12].xyz,float(bounce)));
TI_STORE(p+uint2(0,1)*sz,float4(uv.xy,state.cone));
TI_STORE(p+uint2(1,1)*sz,float4(boundary.from_ior,boundary.to_ior,float(state.media.depth),float(pick.through)));
TI_STORE(p+uint2(2,1)*sz,float4(state.log_pdf,state.survival,survival,float(state.atoms|(pick.delta<<bounce))));
TI_STORE(p+uint2(0,2)*sz,pair.light_ray);
TI_STORE(p+uint2(1,2)*sz,pair.light_pdf);
TI_STORE(p+uint2(2,2)*sz,pair.scatter_pdf);
TI_STORE(p+uint2(0,3)*sz,pair.visibility);
TI_STORE(p+uint2(1,3)*sz,float4(m[0].rgb,m[1].y));
TI_STORE(p+uint2(2,3)*sz,float4(float(hit.obj),float(hit.prim),m[14].x,reverse_pdf));
}
