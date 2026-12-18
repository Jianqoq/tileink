// Reservoirs own only the requested next-event terms. Reconstruct selected
// paths in random-number space, evaluating actual material factors instead
// of the proxy used for reservoir selection. The weight is not a PDF.
float3 ti_resolve_connection(uint2 p,uint mode,TiHit hit,float3 view,TiFootprint frame,float2 cone,TiMedia media,out float3 diffuse){
    diffuse=0;
    float3 fraction=0;
    uint2 row=uint2(0,settings.region.y);
    float4 proposal=TI_LOAD(reservoir_samples,p+2u*row);
    if(proposal.x<=0||proposal.w<=0)return 0;
    float4 ray=TI_LOAD(reservoir_samples,p);
    float4 source=TI_LOAD(reservoir_samples,p+row);
    uint count=1u,seed=0u;
    float probability=1;
    if(mode==2u){
        count=uint(TI_LOAD(reservoir_samples,p+3u*row).w);
        float4 path=TI_LOAD(reservoir_samples,p+4u*row);
        seed=uint(path.x)|(uint(path.y)<<16u);
        probability=path.w;
        if(probability<=0 || count==0u || count>8u)return 0;
    }
    float3 beta=1;
    [loop]for(uint i=1u;i<=count;i++){
        beta*=ti_beer(ti_volume(media),hit.t,true);
        float4 m[16],uv;
        float3 dn[2];
        if(!ti_path_material(hit,view,cone.x,frame,dn,m,uv)||(uint(m[1].w)&2u)!=0u)return 0;
        TiInterface boundary=ti_boundary(media,hit.obj,m[14].z>0,max(1.0f,m[3].z),m[8].w>0);
        TiLobes l=ti_material_lobes(m,hit.normal,view,boundary);
        float3 matte;
        if(i==count){
            // Reconnection belongs to the replayed endpoint. A stale or
            // mismatched packet must not illuminate a different surface.
            if(mode==2u){
                float3 anchor=TI_LOAD(reservoir_samples,p+3u*row).xyz;
                if(distance(anchor,hit.position)>max(1e-4f,1e-5f*length(anchor)))return 0;
            }
            TiConnection c=(TiConnection)0;
            c.ray.direction=ray.xyz;c.ray.distance_to_light=ray.w;
            c.ray.emission=source.rgb;c.id=uint(source.w);
            c.ray.cone=proposal.z;c.ray.density=proposal.y;
            c.mass=1;
            c.weight=proposal.x*proposal.w/probability;
            if(dot(hit.normal,ray.xyz)<0 && !ti_cross(media,boundary,hit.obj))return 0;
            float3 li=ti_incident(c,ti_bsdf_pdf(l,view,ray.xyz,hit.normal),ti_volume(media));
            float3 result=beta*li*ti_response(m,l,hit.normal,view,ray.xyz,false,matte);
            diffuse=i==1u?beta*li*matte:result*fraction;
            return result;
        }
        uint key=ti_pcg(seed^ti_pcg(i));
        float2 u=float2(ti_unit(ti_pcg(key)),ti_unit(ti_pcg(key^0xc45d1327u)));
        float2 choices=float2(ti_unit(ti_pcg(key^0x438926fbu)),ti_unit(ti_pcg(key^0x8b35d129u)));
        TiScatter x=ti_sample_bsdf(l,hit.normal,view,u,choices);
        if(x.pdf<=0)return 0;
        float3 f=ti_response(m,l,hit.normal,view,x.dir,x.delta!=0u,matte);
        if(i==1u)fraction=saturate(matte/max(f,1e-30f));
        beta*=f/x.pdf;
        if(x.through!=0u && !ti_cross(media,boundary,hit.obj))return 0;
        TiHit target;
        float3 start=ti_scatter_origin(hit,x.through!=0u,m[8].w>0,view,i>1u && media.depth>0u);
        if(!ti_closest_from(start,x.dir,0,3.402823466e38f,255u,uint2(hit.obj,hit.prim),target))return 0;
        cone=ti_advance_cone(cone,target.t,x.spread,x.through!=0u && l.thin==0u?l.eta:1);
        frame=ti_scattered_frame(frame,view,l,dn,x,target);
        hit=target;view=-x.dir;
    }
    return 0;
}
