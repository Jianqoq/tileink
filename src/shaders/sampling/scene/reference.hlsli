
float3 ti_reference(uint2 p,uint index,out bool valid,out TiSignals signals,out bool pending){
    pending=false;
    signals=(TiSignals)0;
    valid=true;
    uint4 config=TI_RAW(0);
    uint4 mode=TI_RAW(4);
#if !TI_REPLAY
    mode.y=0u;
#endif
    // One reservoir estimates one primary sample. Additional SPP use
    // independent camera and continuation draws, not copies of the bank.
    if((index&0x3fffffffu)!=0u)mode.y=0;
    TiMedia media=ti_media(asfloat(TI_RAW(1).x));
    float3 radiance=0,beta=1,origin,view,primary=0,fraction=0;
    TiHit hit;
    TiFootprint frame;
    float2 cone;
    float prev_pdf=1;
    float3 receiver=0,receiver_n=0;
    bool atom=true,found=true,reused=mode.y!=0u;
    uint start=0;
#if TI_WAVEFRONT
    start=settings.features.x;
    uint id=p.x+p.y*settings.region.x;
    if(start>0){
        ti_resume(id,hit,found,origin,view,beta,radiance,prev_pdf,atom,media,receiver,receiver_n,
            cone,frame,signals,primary,fraction,reused);
    }else
#endif
    {
#if TI_GUIDING
        if(index==0u)guide_out[p]=0;
#endif
#if TI_OPTICAL
        if(index==0u){
            secondary_out[p]=float4(1e8f,1e8f,1e8f,1e8f);
            secondary_out[p+uint2(0,settings.region.y)]=0;
        }
#endif
        float2 u=mode.x+mode.y+TI_SIGNALS==0u?ti_path_sample(p,config.w,0,index):float2(0.5f,0.5f);
        float2 clip=((float2(p)+u)/settings.region.xy-0.5f)*float2(2,-2);
        float4 a=ti_unproject(float4(clip,float(config.y),1));
        float4 b=ti_unproject(float4(clip,float(1u-config.y),1));
        origin=a.xyz/a.w;
        float3 ray=b.w==0?b.xyz:b.xyz/b.w-origin;
        view=-normalize(ray);
        if(mode.x!=0u){
            uint2 row=uint2(0,settings.region.y);
            float4 pos=TI_LOAD(primary_hits,p+3u*row);
            if(pos.w<=0){signals.emission=ti_environment(-view);return signals.emission;}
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
            {signals.emission=ti_environment(-view);return signals.emission;}
        frame=ti_camera_frame(hit.position,view,hit.normal);
        cone=ti_camera_cone(hit.position);
#if !TI_SURFACE_ONLY
        if(!ti_interior(media,hit.position,view,uint2(hit.obj,hit.prim))){valid=false;return 0;}
#endif
    }
    uint3 domains=asuint(settings.gates.xyz);
    // A single replay represents an entire depth interval. Keep an
    // independent connection per depth as a defensive estimator. Both
    // weights are fixed before sampling; never reject a bright winner.
    float bank_weight=mode.y==2u?rcp(2.0f+float(mode.w-mode.z)):1.0f;
    if(start==0 && reused){
        radiance=bank_weight*ti_resolve_connection(p,mode.y,hit,view,frame,cone,media,signals.diffuse);
        signals.diffuse*=bank_weight;
    }
#if TI_VCM
    float reserved=0;
    bool prior_connectable=false;
#endif
    [loop]for(uint bounce=start;bounce<=settings.features.y+1u;bounce++){
        signals.segments=float(bounce+1u);
#if TI_SURFACE_ONLY
        TiVolume v=(TiVolume)0;
#else
        TiVolume v=ti_volume(media);
#endif
        float distance=found?hit.t:3.402823466e38f;
        float free_path=3.402823466e38f;
        if(v.rate>0)free_path=-log(max(1e-10f,1-ti_path_sample(p,TI_RAW(3).x,bounce,bounce==1u?index&0x3fffffffu:index).x))/v.rate;
        bool volume=free_path<distance;
        if(bounce==1u)signals.distance=min(65504.0f,min(free_path,distance));
        float emission_weight=1;
#if TI_VCM
        emission_weight=ti_camera_share(reserved,bounce>0?bounce-1u:0u);
#endif
        if(bounce>0)radiance+=emission_weight*beta*ti_panels(receiver,receiver_n,-view,min(distance,free_path),prev_pdf,atom,v);
        beta*=ti_beer(v,min(distance,free_path),false);
        if(!volume && !found){
            if(config.x!=0u)radiance+=beta*ti_environment(-view)*(atom?1:ti_power(prev_pdf,ti_source_mass(settings.region.z-1u,receiver,receiver_n)*ti_sky_mixture(-view,receiver_n,ti_sky_density(-view))));
            break;
        }
        uint2 face=uint2(hit.obj,hit.prim);
        TiScatter x=(TiScatter)0;
        float3 dn[2];
        TiLobes l=(TiLobes)0;
        float eta=1;
        float2 pair_u=ti_path_sample(p,domains.y,bounce,index);
        if(volume){
#if TI_VCM
            // Surface connections never replace a phase-function vertex.
            reserved=0;prior_connectable=false;
#endif
            reused=false;
            if(bounce>settings.features.y)break;
            beta*=v.albedo;
            hit.position=origin-view*free_path;
            hit.normal=view;
            face=uint2(~0u,~0u);
            TiConnection c=ti_connect(hit,true,true,p,bounce,index);
            x.pdf=0.079577471546f;
            if(c.weight>0)radiance+=beta*x.pdf*ti_incident(c,x.pdf,v);
            x.dir=ti_phase_direction(pair_u);
            x.spread=1;
            origin=hit.position;
        }else{
            bool registered;
            float3 le=ti_mesh_emission(hit,-view,prev_pdf,atom,receiver,receiver_n,registered);
            radiance+=emission_weight*beta*le;
            float4 m[16],uv;
            if(!ti_path_material(hit,view,cone.x,frame,dn,m,uv)){valid=false;break;}
            if(!registered)radiance+=beta*m[2].rgb*m[2].w;
            if(bounce==0u)signals.emission=beta*(registered?le:m[2].rgb*m[2].w);
            if((uint(m[1].w)&2u)!=0u){
                radiance+=beta*m[0].rgb;
                if(bounce==0u)signals.emission+=beta*m[0].rgb;
                break;
            }
            if(bounce>settings.features.y)break;
#if TI_SURFACE_ONLY
            m[8].w=0;
#endif
            TiInterface boundary=ti_boundary(media,hit.obj,m[14].z>0,max(1.0f,m[3].z),m[8].w>0);
            l=ti_material_lobes(m,hit.normal,view,boundary);
            // Decide before drawing any outgoing direction or emitter here.
            // Never condition the branching factor on an observed bright hit.
            if(bounce==1u && TI_RAW(5).w!=0u && any(fraction>0) &&
                max(m[1].x,m[8].z)>0 && max(l.alpha.x,l.alpha.y)<0.25f)
                signals.split=true;
            float3 matte;
            if(bounce==0u){
                signals.normal=l.n;
                signals.roughness=sqrt(sqrt(l.alpha.x*l.alpha.y));
                signals.albedo=saturate(m[0].rgb)*(1-saturate(m[1].x))*(1-saturate(m[8].z));
                float r=(1-l.eta)/(1+l.eta);
#if TI_SIGNALS
                // A diffuse continuation (or a dark hit) cannot describe the
                // geometry seen through a polished dielectric. Trace the
                // dominant smooth lobe once, independent of radiance and SPP.
                if(index==0u && signals.roughness<0.3f && max(m[1].x,m[8].z)>0.5f){
#if TI_OPTICAL
                    ti_secondary(p,hit,l,view,m[8].z>0.5f && m[1].x<0.5f,media,boundary,signals);
#else
                    bool through=m[8].z>0.5f && m[1].x<0.5f;
                    float3 dir=l.thin!=0u?-view:refract(-view,l.n,l.eta);
                    through=through && dot(dir,dir)>0 && dot(dir,hit.normal)<0;
                    if(!through)dir=reflect(-view,l.n);
                    TiHit guide;
                    float3 from=ti_depart(hit,through,m[8].w>0);
                    signals.specular_distance=ti_closest_from(from,dir,0,65504,255u,face,guide)?min(guide.t,65504.0f):65504.0f;
                    signals.motion=TI_LOAD(primary_hits,p+uint2(0,2u*settings.region.y)).xy;
#endif
                }
#endif
                signals.f0=lerp(r*r*saturate(m[4].rgb*m[4].w),saturate(m[0].rgb),saturate(m[1].x));
            }
#if TI_GUIDING || TI_PHOTONS
            float4 proposal=0,alternate=0;
            // A reservoir owns the original primary prefix. Fit proposals
            // only to independent paths, never change a replay density.
            // World-space photons also guide receivers behind transparent
            // interfaces. Screen-space history belongs to the primary only.
            if(!reused){
#if TI_PHOTONS
                proposal=ti_photon_guide(hit,l);
#endif
#if TI_GUIDING
                // Screen history was already consumed by the training pass.
                // Avoid refitting the same nine taps on every camera sample.
                if(proposal.w==0 && bounce<2u && ti_wants_guide(TI_RAW(17).y!=0u,l.diffuse,l.glass,l.back,max(beta.x,max(beta.y,beta.z))))
                    proposal=ti_world_guide(hit,l,ti_fine_probe(index,p,bounce),alternate);
#endif
            }
#endif
#if TI_VCM
            bool eligible=ti_connectable(l,media);
            if(prior_connectable)reserved+=ti_vm_share+(eligible?ti_vc_share:0);
            prior_connectable=eligible;
            if(eligible && bounce<settings.features.y){
                float3 via_matte;
                radiance+=beta*ti_vertex_estimate(hit,l,m,view,p,bounce,index,via_matte);
                if(bounce==0u)signals.diffuse+=beta*via_matte;
            }
#endif
            TiConnection c=(TiConnection)0;
            float local_weight=reused&&bounce>=mode.z&&bounce<=mode.w?1-bank_weight:1;
            if(local_weight>0 && settings.region.z!=0u){
#if TI_SORTED
                if(start==1u && bounce==1u){
                    uint addr=(id+1u)*TI_RAW(3).w-32u;
                    float4 ray=asfloat(path_state.Load4(addr)),em=TI_LOAD(direct_light,p);
                    uint4 w=path_state.Load4(addr+16);
                    c.ray.direction=ray.xyz;c.ray.distance_to_light=ray.w;
                    c.ray.emission=em.xyz;c.ray.cone=em.w;
                    c.weight=asfloat(w.x);c.mass=asfloat(w.y);c.ray.density=asfloat(w.z);c.id=w.w;
                }else
#endif
                c=ti_connect(hit,false,l.glass>0||m[10].w>0,p,bounce,index);
            }
            if(c.weight>0){
                float3 d=c.ray.direction;
                TiVolume outgoing=v;
                if(dot(d,hit.normal)<0 && boundary.op!=0u){
                    TiMedia other=media;
                    if(ti_cross(other,boundary,hit.obj))outgoing=ti_volume(other);
                }
                float density=ti_bsdf_pdf(l,view,d,hit.normal);
#if TI_GUIDING || TI_PHOTONS
                density=ti_guided_pdf(proposal,alternate,d,density);
#endif
#if TI_VCM
                if(c.ray.density>0 && c.ray.distance_to_light<3e38f)
                    local_weight*=ti_camera_share(reserved,bounce);
#endif
                float3 li=local_weight*ti_incident(c,density,outgoing);
                radiance+=beta*li*ti_response(m,l,hit.normal,view,d,false,matte);
                if(bounce==0u)signals.diffuse+=beta*li*matte;
            }
            float2 choices=ti_path_sample(p,domains.x,bounce,index);
            // Four-way fanout stratifies the Fresnel decision with a common
            // random rotation. Correlate no other suffix dimensions.
            if(signals.split && bounce==1u && TI_RAW(5).w==3u)
                choices.y=frac(ti_path_sample(p,domains.x,bounce,index&0x3fffffffu).y+0.25f*float(index>>30u));
#if TI_GUIDING || TI_PHOTONS
            x=ti_guided_sample(proposal,alternate,l,hit.normal,view,pair_u,choices);
            if(bounce==0u)signals.proposal=x.dir;
#else
            x=ti_sample_bsdf(l,hit.normal,view,pair_u,choices);
#endif
            if(x.pdf<=0)break;
            float3 f=ti_response(m,l,hit.normal,view,x.dir,x.delta!=0u,matte);
            if(bounce==0u){fraction=saturate(matte/max(1e-30f,f));primary=radiance;}
#if TI_CACHE
            // Only smooth, diffuse-dominated continuation is replaceable.
            // The remaining pixels trace full paths and train the next update.
            // At most one cached continuation per pixel. Its influence
            // decays with SPP. Reject silhouettes and depth discontinuities.
            if(index==0u && bounce==0u && TI_RAW(5).z>8 && all(fraction>0.90f) &&
                (ti_pcg(p.x+settings.region.x*p.y+settings.region.w*379u)&1u)==0u){
                uint2 step_y=uint2(0,settings.region.y);
                float2 motion=TI_LOAD(primary_hits,p+2*step_y).xy;
                int2 q=int2(floor(float2(p)+motion+0.5f));
                if(TI_RAW(17).z>0u){
                    float4x4 vp=float4x4(asfloat(TI_RAW(18)),asfloat(TI_RAW(19)),asfloat(TI_RAW(20)),asfloat(TI_RAW(21)));
                    float4 clip=mul(vp,float4(hit.position,1));
                    q=clip.w>0 && clip.z>=0 && clip.z<=clip.w?
                        int2(floor((clip.xy/clip.w*float2(0.5f,-0.5f)+0.5f)*settings.region.xy)):int2(-1,-1);
                }
                if(all(q>0)&&all(q+1<int2(settings.region.xy))){
                    float3 current=TI_LOAD(primary_hits,p+3*step_y).xyz;
                    float3 last=TI_LOAD(cached_hits,q+3*step_y).xyz;
                    float radius=0.01f*max(0.01f,hit.t);
                    bool stable=length(current-last)<radius;
                    [unroll]for(int axis=0;axis<4;axis++){
                        int2 offset=axis<2?int2(axis*2-1,0):int2(0,axis*2-5);
                        float4 surface=TI_LOAD(cached_hits,q+offset);
                        stable=stable&&dot(surface.xyz,hit.normal)>0.97f&&abs(surface.w-hit.t)<radius;
                    }
                    float4 old=TI_LOAD(cached_hits,q);
                    float4 id=TI_LOAD(cached_hits,q+step_y);
                    float4 estimate=TI_LOAD(irradiance,q);
                    if(stable&&all(uint2(id.xy)==face)&&dot(old.xyz,hit.normal)>0.97f&&
                        abs(old.w-hit.t)<0.05f*max(0.01f,hit.t)&&all(isfinite(estimate.rgb))&&
                        any(estimate.rgb>0)&&all(estimate.rgb>=0)){
                        float3 indirect=estimate.rgb*signals.albedo;
                        signals.diffuse+=indirect;
                        return radiance+indirect;
                    }
                }
            }
#endif
            beta*=f/x.pdf;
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
        receiver=hit.position;receiver_n=ti_proposal_axis(hit,volume);
        hit=target;
        view=-x.dir;
        prev_pdf=x.pdf;
        atom=x.delta!=0u;
#if TI_WAVEFRONT
        // Sort only populated first extensions. Misses (including paths
        // inside a medium) finish locally. The sparse tail stays in registers.
        if(!TI_SORTED || (bounce==0 && found && settings.features.y>0)){
        ti_suspend(id,hit,found,origin,view,beta,radiance,prev_pdf,atom,media,receiver,receiver_n,
            cone,frame,signals,primary,fraction,reused);
        pending=true;
        return 0;
        }
#endif
    }
    signals.diffuse+=fraction*(radiance-primary);
    signals.training=float4(fraction*(radiance-primary),1);
#if TI_GUIDING
    if(index==0u && valid && all(isfinite(signals.training)))
        guide_out[p]=float4(signals.proposal,max(0,ti_luma(signals.training.rgb)));
#endif
    return radiance;
}
