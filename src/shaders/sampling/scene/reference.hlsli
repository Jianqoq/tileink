// One path per camera address. The light and scatter connections at a vertex
// already account for the next emitter, including a miss. Adding emission
// again at the next hit would double count that same path.
float3 ti_reference(uint2 p,uint index,out bool valid){
    valid=true;
    uint4 config=TI_RAW(0);
    float2 u=ti_path_sample(p,config.w,0,index);
    float2 clip=((float2(p)+u)/settings.region.xy-0.5f)*float2(2,-2);
    float4 a=ti_unproject(float4(clip,float(config.y),1));
    float4 b=ti_unproject(float4(clip,float(1u-config.y),1));
    float3 origin=a.xyz/a.w;
    float3 ray=b.w==0?b.xyz:b.xyz/b.w-origin;
    float3 view=-normalize(ray);
    TiHit hit;
    if(!ti_closest(origin,-view,0,b.w==0?3.402823466e38f:length(ray),config.z,hit)){
        if(config.x==0u)return 0;
        uint w,h;
        sky.GetDimensions(w,h);
        return TI_LOAD(sky,ti_sky_pixel(-view,w-1u,h)).rgb;
    }
    float3 radiance=0,beta=1;
    TiFootprint frame=ti_camera_frame(hit.position,view,hit.normal);
    float2 cone=ti_camera_cone(hit.position);
    TiMedia media=ti_media(asfloat(TI_RAW(1).x));
    uint3 domains=asuint(settings.gates.xyz);
    [loop]for(uint bounce=0;bounce<=settings.features.y;bounce++){
        float4 m[16],uv;
        float3 dn[2];
        if(!ti_path_material(hit,view,cone.x,frame,dn,m,uv)){valid=false;break;}
        uint2 face=uint2(hit.obj,hit.prim);
        if(bounce==0){
            radiance=m[2].rgb*m[2].w;
            if(m[8].w>0 && !ti_interior(media,hit.position,view,face)){valid=false;break;}
        }
        if((uint(m[1].w)&2u)!=0u){radiance+=beta*m[0].rgb;break;}
        TiInterface boundary=ti_boundary(media,hit.obj,m[14].z>0,max(1.0f,m[3].z),m[8].w>0);
        TiLobes l=ti_material_lobes(m,hit.normal,view,boundary);
        TiScatter x=ti_sample_bsdf(l,hit.normal,view,ti_path_sample(p,domains.y,bounce,index),
            ti_path_sample(p,domains.x,bounce,index));
        TiPair pair=ti_pair(hit,l,view,x,p,bounce,index);
        if(any(pair.direct>0))
            radiance+=beta*pair.direct*ti_response(m,l,hit.normal,view,pair.light_ray.xyz,false);
        if(x.pdf<=0)break;
        beta*=ti_response(m,l,hit.normal,view,x.dir,x.delta!=0u)/x.pdf;
        radiance+=beta*pair.scattered;
        if(bounce==settings.features.y||!any(beta>0))break;
        if(x.through!=0u && !ti_cross(media,boundary,hit.obj)){valid=false;break;}
        TiHit target;
        float3 start=ti_depart(hit,x.through!=0u,m[8].w>0);
        if(!ti_closest_from(start,x.dir,0,3.402823466e38f,255u,face,target))break;
        float eta=x.through!=0u && l.thin==0u?l.eta:1;
        cone=ti_advance_cone(cone,target.t,x.spread,eta);
        frame=ti_scattered_frame(frame,view,l,dn,x,target);
        hit=target;
        view=-x.dir;
    }
    return radiance;
}
