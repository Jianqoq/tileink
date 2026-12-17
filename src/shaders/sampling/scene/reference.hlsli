// Radiance transport in scene-linear units. A path vertex owns one
// next-event connection and its continuation owns the complementary
// emitter hit. Volume events count against the same depth limit.
float3 ti_reference(uint2 p,uint index,out bool valid){
    valid=true;
    uint4 config=TI_RAW(0);
    uint4 mode=TI_RAW(4);
    float2 u=mode.x+mode.y==0u?ti_path_sample(p,config.w,0,index):float2(0.5f,0.5f);
    float2 clip=((float2(p)+u)/settings.region.xy-0.5f)*float2(2,-2);
    float4 a=ti_unproject(float4(clip,float(config.y),1));
    float4 b=ti_unproject(float4(clip,float(1u-config.y),1));
    float3 origin=a.xyz/a.w;
    float3 ray=b.w==0?b.xyz:b.xyz/b.w-origin;
    float3 view=-normalize(ray);
    TiHit hit;
    if(mode.x!=0u){
        uint2 row=uint2(0,settings.region.y);
        float4 pos=TI_LOAD(primary_hits,p+3u*row);
        if(pos.w<=0)return ti_environment(-view);
        float4 normal=TI_LOAD(primary_hits,p),face_id=TI_LOAD(primary_hits,p+row);
        // Validate engine-provided raster indices before using them to
        // address the unbounded geometry descriptor array.
        if(!all(isfinite(pos))||!all(isfinite(normal))||!all(isfinite(face_id))||
           normal.w<0 || abs(dot(normal.xyz,normal.xyz)-1)>0.002f ||
           any(face_id.xy<0)||any(face_id.xy!=floor(face_id.xy))||
           any(face_id.zw<0)||face_id.z+face_id.w>1.00001f||
           face_id.x>=ti_table(objects,0u).x){valid=false;return 0;}
        if(face_id.y>=ti_table(objects,1u+uint(face_id.x)*5u).y){valid=false;return 0;}
        hit.position=pos.xyz;hit.t=normal.w;hit.normal=normal.xyz;
        hit.obj=uint(face_id.x);hit.prim=uint(face_id.y);hit.uv=face_id.zw;
    }else if(!ti_closest(origin,-view,0,b.w==0?3.402823466e38f:length(ray),config.z,hit))
        return ti_environment(-view);
    float3 radiance=0,beta=1;
    TiFootprint frame=ti_camera_frame(hit.position,view,hit.normal);
    float2 cone=ti_camera_cone(hit.position);
    TiMedia media=ti_media(asfloat(TI_RAW(1).x));
    uint3 domains=asuint(settings.gates.xyz);
    if(!ti_interior(media,hit.position,view,uint2(hit.obj,hit.prim))){valid=false;return 0;}
    float prev_pdf=1;
    bool atom=true,found=true,reused=mode.y!=0u;
    if(reused)radiance=ti_resolve_connection(p,mode.y,hit,view,frame,cone,media);
    [loop]for(uint bounce=0;bounce<=settings.features.y+1u;bounce++){
        TiVolume v=ti_volume(media);
        float distance=found?hit.t:3.402823466e38f;
        float free_path=3.402823466e38f;
        if(v.rate>0)free_path=-log(max(1e-10f,1-ti_path_sample(p,TI_RAW(3).x,bounce,index).x))/v.rate;
        bool volume=free_path<distance;
        if(bounce>0)radiance+=beta*ti_panels(origin,-view,min(distance,free_path),prev_pdf,atom,v);
        beta*=ti_beer(v,min(distance,free_path),false);
        if(!volume && !found){
            if(config.x!=0u)radiance+=beta*ti_environment(-view)*(atom?1:ti_power(prev_pdf,ti_sky_density(-view)));
            break;
        }
        uint2 face=uint2(hit.obj,hit.prim);
        TiScatter x=(TiScatter)0;
        float3 dn[2];
        TiLobes l=(TiLobes)0;
        float eta=1;
        float2 pair_u=ti_path_sample(p,domains.y,bounce,index);
        if(volume){
            reused=false;
            if(bounce>settings.features.y)break;
            beta*=v.albedo;
            hit.position=origin-view*free_path;
            hit.normal=view;
            face=uint2(~0u,~0u);
            TiConnection c=ti_connect(hit,true,p,bounce,index);
            x.pdf=0.079577471546f;
            if(c.weight>0)radiance+=beta*x.pdf*ti_incident(c,x.pdf,v);
            x.dir=ti_phase_direction(pair_u);
            x.spread=1;
            origin=hit.position;
        }else{
            bool registered;
            float3 le=ti_mesh_emission(hit,-view,prev_pdf,atom,registered);
            radiance+=beta*le;
            float4 m[16],uv;
            if(!ti_path_material(hit,view,cone.x,frame,dn,m,uv)){valid=false;break;}
            if(!registered)radiance+=beta*m[2].rgb*m[2].w;
            if((uint(m[1].w)&2u)!=0u){radiance+=beta*m[0].rgb;break;}
            if(bounce>settings.features.y)break;
            TiInterface boundary=ti_boundary(media,hit.obj,m[14].z>0,max(1.0f,m[3].z),m[8].w>0);
            l=ti_material_lobes(m,hit.normal,view,boundary);
            TiConnection c=(TiConnection)0;
            if(!reused||bounce<mode.z||bounce>mode.w)c=ti_connect(hit,false,p,bounce,index);
            if(c.weight>0){
                float3 d=c.ray.direction;
                TiVolume outgoing=v;
                if(dot(d,hit.normal)<0 && boundary.op!=0u){
                    TiMedia other=media;
                    if(ti_cross(other,boundary,hit.obj))outgoing=ti_volume(other);
                }
                float3 li=ti_incident(c,ti_bsdf_pdf(l,view,d,hit.normal),outgoing);
                radiance+=beta*li*ti_response(m,l,hit.normal,view,d,false);
            }
            x=ti_sample_bsdf(l,hit.normal,view,pair_u,ti_path_sample(p,domains.x,bounce,index));
            if(x.pdf<=0)break;
            beta*=ti_response(m,l,hit.normal,view,x.dir,x.delta!=0u)/x.pdf;
            if(x.through!=0u && !ti_cross(media,boundary,hit.obj)){valid=false;break;}
            origin=ti_depart(hit,x.through!=0u,m[8].w>0);
            eta=x.through!=0u && l.thin==0u?l.eta:1;
        }
        if(!any(beta>0))break;
        TiHit target;
        found=ti_closest_from(origin,x.dir,0,3.402823466e38f,255u,face,target);
        if(found){
            cone=ti_advance_cone(cone,target.t,x.spread,eta);
            if(volume)frame=(TiFootprint)0;
            else frame=ti_scattered_frame(frame,view,l,dn,x,target);
        }
        hit=target;
        view=-x.dir;
        prev_pdf=x.pdf;
        atom=x.delta!=0u;
    }
    return radiance;
}
