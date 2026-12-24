// Local and the single-volume integrator can release material data
// before traversal without extending a full nested-medium stack's lifetime.
#define TI_DEFER_VISIBILITY TI_GUIDE_SUFFIX
#ifndef TI_INLINE_PATH
#define TI_INLINE_PATH 0
#endif
// A single binary cutout makes visibility zero or one, including thin
// sheets. In dense cutouts most light connections can be blocked. Test
// visibility before evaluating the direct BSDF and MIS in these kernels.
#if TI_SINGLE_CUTOUT && TI_LOCAL_CONE && TI_ROUGH_BASE && !TI_DEFER_VISIBILITY
#if !defined(__spirv__) || TI_FUSED_LOCAL || (TI_LOCAL_RESUME && TI_LOCAL_FIXED && TI_LOCAL_SINGLE && !TI_ROULETTE)
#define TI_VISIBILITY_FIRST 1
#endif
#endif

// On a standard thin surface a sampled light can contribute on the back
// only through diffuse transmission. Keep the same tangent case and both
// normal tests as ti_response. A solid interface or coat needs its own test.
#if TI_VISIBILITY_FIRST || (TI_DISTANT_PATH && TI_STANDARD && TI_SURFACE_ONLY)
bool ti_lit_side(float3 normal,float3 shading,float3 dir,float back){
    float cosine=dot(dir,shading);
    return dot(normal,dir)>0.0f ? cosine>0.0f : (cosine<0.0f && back>0.0f);
}
#endif

// The compact suffix never owns the primary guides or the first indirect distance.
#if TI_GUIDE_SUFFIX
#define TI_FIRST_HIT(bounce) false
#else
#define TI_FIRST_HIT(bounce) ((bounce)==0u)
#endif

float3 ti_camera_ray(float2 pixel,out float3 origin,out float far_t){
    uint reverse=TI_RAW(0).y;
    float2 clip=(pixel/settings.region.xy-0.5f)*float2(2,-2);
    float4 a=ti_unproject(float4(clip,float(reverse),float(1u-reverse)));
    float4 b=ti_unproject(float4(clip,float(1u-reverse),float(reverse)));
    origin=a.xyz/a.w;
    float3 ray=b.w==0?b.xyz:b.xyz/b.w-origin;
    far_t=b.w==0?3.402823466e38f:length(ray);
    return ray;
}



// Both inline misses and misses at the Local queue cut use exactly the
// same competing sky density and throughput multiplication order.
float3 ti_sky_miss(float3 beta,float3 dir,bool atom,float pdf,float3 receiver,float3 n){
    if(atom)return beta*ti_environment(dir);
    float mass=ti_source_mass(settings.region.z-1u,receiver,n);
    return beta*ti_environment(dir)*ti_power(pdf,mass*ti_sky_mixture(dir,n,ti_sky_density(dir),true));
}

#if TI_ROULETTE
float ti_survival(float3 beta){
    return clamp(asfloat(TI_RAW(17).z)*max(beta.x,max(beta.y,beta.z)),0.125f,1.0f);
}
// Zero denotes rejection. The random dimension and compensation are
// the same whether we decide before or after tracing the first segment.
float ti_first_receiver(uint2 p,uint index,float3 beta){
    float survive=ti_survival(beta);
    uint key=ti_pcg(settings.options.x^0xcf236913u^settings.region.w);
    key=ti_pcg(ti_pcg(ti_pcg(key^p.x)^p.y)^index);
    return ti_unit(key)>=survive?0.f:survive;
}
#endif

void ti_primary_guides(uint2 p,uint index,TiHit hit,float3 view,float4 m[16],TiLobes l,
                       TiMedia media,TiInterface boundary,float3 dn[2],inout TiSignals signals){
    uint2 face=uint2(hit.obj,hit.prim);
    signals.normal=l.n;
    signals.roughness=sqrt(sqrt(l.alpha.x*l.alpha.y));
#if TI_RESTIR_PT
    if(media.depth==0u && boundary.op==0u){
        signals.pt.surface.position=hit.position;
        signals.pt.surface.normal=hit.normal;
        signals.pt.surface.face=face;
        signals.pt.surface.uv=hit.uv;
        signals.pt.surface.view=view;
        signals.pt.draw.source=ti_pt_index(p);
        signals.pt.draw.frame=settings.region.w;
        signals.pt.draw.confidence=1;
    }
#endif
    signals.albedo=saturate(m[0].rgb)*(1-saturate(m[1].x))*(1-saturate(m[8].z));
    float r=(1-l.eta)/(1+l.eta);
#if TI_RTXPT
    if(index==0u)ti_rtxpt_guides(p,hit,view,m,l,media,boundary,dn,signals.rr_branch);
#elif TI_SIGNALS
    if(index==0u && signals.roughness<0.3f && max(m[1].x,m[8].z)>0.5f){
        bool through=m[8].z>0.5f && m[1].x<0.5f;
        float3 dir=l.thin!=0u?-view:refract(-view,l.n,l.eta);
        through=through && dot(dir,dir)>0 && dot(dir,hit.normal)<0;
        if(!through)dir=reflect(-view,l.n);
        TiHit guide;
        float3 from=ti_depart(hit,through,m[8].w>0);
        signals.specular_distance=ti_closest_from(from,dir,0,65504,255u,face,guide)?min(guide.t,65504.0f):65504.0f;
        signals.motion=TI_LOAD(primary_hits,p+uint2(0,2u*settings.region.y)).xy;
    }
#endif
    signals.f0=lerp(r*r*saturate(m[4].rgb*m[4].w),saturate(m[0].rgb),saturate(m[1].x));
}

#if TI_NEE_FEEDBACK
void ti_at_begin(uint2 p,TiHit h){
    uint tile=0;
    if(TI_RAW(18).x!=0u){
        float3 previous;
        float2 motion=ti_surface_motion(p,h,previous);
        float2 q=floor(float2(p)+0.5f+motion);
        if(all(q>=0) && all(q<settings.region.xy)){
            uint2 donor=uint2(q);
            uint2 meta=nee_prior.Load2(ti_at_pixel(donor));
            float w=dot(asfloat(TI_RAW(16)),float4(previous,1));
            if(meta.x==h.obj+1u && w>0 && abs(asfloat(meta.y)-w)<=0.02f*w){
                tile=ti_at_tile(donor,settings.region.w-1u);
                uint2 old=0;
                int2 tap[5]={int2(0,0),int2(1,0),int2(-1,0),int2(0,1),int2(0,-1)};
                uint hash=ti_pcg(ti_at_pixel(p)^settings.region.w);
                [unroll]for(uint i=0;i<5;i++){
                    uint2 samplePos=uint2(clamp(int2(donor)+tap[i],0,int2(settings.region.xy)-1));
                    uint2 v=nee_prior.Load2(ti_at_pixel(samplePos)+8u);
                    old=ti_at_merge(old,v,i==0u?TI_AT_FADE:TI_AT_FADE*TI_AT_FADE,hash+i);
                }
                if(old.x!=0u && asfloat(old.y)>=1e-6f){
                    uint addr=ti_at_signatures()+4u*(old.x-1u);
                    if(nee_prior.Load(addr)==nee_output.Load(addr))
                        nee_output.Store2(ti_at_pixel(p)+8u,old);
                }
            }
        }
    }
    float current=dot(asfloat(TI_RAW(11)),float4(h.position,1));
    nee_output.Store2(ti_at_pixel(p),uint2(h.obj+1u,asuint(current)));
    ti_at_start(tile,h.position);
}
#endif
float3 ti_reference(
    uint2 p,uint index,out bool valid,out TiSignals signals,out bool pending
#if TI_LOCAL_RESUME
    ,uint local_address
#endif
){
    pending=false;
#if TI_FRAME_CACHE
    TiFrameVertex seed=(TiFrameVertex)0;
#endif
    signals=(TiSignals)0;
#if TI_RESTIR_PT
    float survival=1;
    TiPtEdge incoming=(TiPtEdge)0;
    TiPtLink link=(TiPtLink)0;
    // Only the portion before the first medium boundary can be shifted
    // without carrying a full volume stack. Its suffix stays on this path.
    bool pt_surface=true;
#endif
    valid=true;
    uint4 config=TI_RAW(0);
    TiMedia media=ti_media(asfloat(TI_RAW(1).x));
    float3 radiance=0,beta=1,origin,view,primary=0,fraction=0;
    TiHit hit;
    TiFootprint frame=(TiFootprint)0;
    float2 cone=0;
    float prev_pdf=1;
    float3 receiver=0,receiver_n=0;
    bool atom=true,found=true;
#if TI_VCM
    float reserved=0;
    bool prior_connectable=false;
#endif
    uint start=0;
#if TI_NEE_FEEDBACK
#if TI_LOCAL_RESUME
    ti_at_resume(p);
#else
    nee_output.Store4(ti_at_pixel(p),0);
#endif
#endif
#if TI_LOCAL_RESUME
    start=TI_LOCAL_SPLIT+1u;
    ti_local_load(local_address,hit,view,beta,radiance,cone,atom,receiver,receiver_n,
        prev_pdf,frame,origin,media,
        signals,primary,fraction
#if TI_VCM
        ,reserved,prior_connectable
#endif
    );
#else
#if TI_WAVEFRONT
    start=settings.features.x;
    uint id=p.x+p.y*settings.region.x;
    if(start>0){
        ti_resume(id,hit,found,origin,view,beta,radiance,prev_pdf,atom,media,receiver,receiver_n,
            cone,frame,signals,primary,fraction);
    }else
#endif
    {
#if TI_GUIDING
        if(index==0u)guide_out[p]=0;
#endif
        // Sample zero stays at the guide location on filtered paths.
        uint film_index=index&0x3fffffffu;
        float2 u=(!TI_SIGNALS && !TI_RTXPT)?ti_path_sample(p,config.w,0,index):float2(0.5f,0.5f);
        if(TI_RAW(4).x!=0u && film_index!=0u)u=ti_path_sample(p,config.w,0,film_index);
        float far_t;
        float3 ray=ti_camera_ray(float2(p)+u,origin,far_t);
        view=-normalize(ray);
#if TI_RTXPT
        if(index==0u){
            // Until a finite surface replaces this sample the environment
            // is at infinity. Camera translation must not move the sky.
            uint2 row=uint2(0,settings.region.y);
            float2 angular=ti_rtxpt_project(p,float4(-view,0),0);
            secondary_out[p]=0;
            secondary_out[p+row]=0;
            secondary_out[p+2*row]=0;
            secondary_out[p+3*row]=float4(angular,0,0);
        }
#endif
#if TI_INLINE_PATH
        // This variant has no medium, mesh emitter or ray differential.
        // Keep indices and barycentrics until the material fetch can resolve
        // both geometry and shading attributes from the same triangle.
        bool covered=ti_trace_from(origin,-view,0,far_t,config.z,uint2(~0u,~0u),~0u,hit);
        if(!covered){
            signals.emission=ti_environment(-view);
            return signals.emission;
        }
#else
        if(!ti_closest(origin,-view,0,far_t,config.z,hit)){
            signals.emission=ti_environment(-view);return signals.emission;
        }
#endif
#if TI_NEE_FEEDBACK
        ti_at_begin(p,hit);
#endif
#if (!TI_STANDARD || !TI_NO_MAPS) && !TI_LINEAR_REPEAT && !TI_LINEAR_MAPS
        // Unmapped and fixed level-zero materials never use the footprint.
        frame=ti_camera_frame(hit.position,view,hit.normal);
        cone=ti_camera_cone(hit.position);
#endif
#if !TI_SURFACE_ONLY && !TI_OPEN_ONLY
        if(TI_RAW(4).z!=0u && !ti_interior(media,hit.position,view,uint2(hit.obj,hit.prim))){valid=false;return 0;}
#endif
    }
#endif
#if TI_RTXPT && (TI_WAVEFRONT || TI_LOCAL_RESUME)
    if(start>0u && index==0u)ti_rr_resume(p,signals);
#endif
    uint3 domains=asuint(settings.gates.xyz);
#if TI_PRIMARY_QUEUE && !TI_LOCAL_RESUME
    do{
        const uint bounce=0u;
#else
    [loop]for(uint bounce=start;bounce<=settings.features.y+1u;bounce++){
#endif
        signals.segments=float(bounce+1u);
#if TI_SURFACE_ONLY || TI_OPEN_ONLY
        TiVolume v=(TiVolume)0;
#else
        TiVolume v=ti_volume(media);
#endif
        float distance=found?hit.t:3.402823466e38f;
        float free_path=3.402823466e38f;
#if (TI_SURFACE_ONLY && TI_FUSED_LOCAL) || TI_OPEN_ONLY
        // Keep volume scattering and its shadow traversal out of the fused
        // loop. Other schedules retain their shared free-flight arithmetic.
        const bool volume=false;
#else
        if(v.rate>0)free_path=-log(max(1e-10f,1-ti_path_sample(p,TI_RAW(3).x,bounce,bounce==1u?index&0x3fffffffu:index).x))/v.rate;
        bool volume=free_path<distance;
#endif
#if !TI_GUIDE_SUFFIX
        if(bounce==1u)signals.distance=min(65504.0f,min(free_path,distance));
#endif
        float emission_weight=1;
#if TI_VCM
        emission_weight=ti_camera_share(reserved,bounce>0?bounce-1u:0u);
#endif
#if TI_RESTIR_PT
        float3 endpoint=0;
#endif
        // Terminal visibility proves the analytic panel list is empty.
        // Specialize the loop only with the fixed level-zero sampler.
#if !TI_AREA_ONLY && !(TI_TERMINAL_VISIBILITY && TI_LINEAR_REPEAT)
        if(bounce>0){
            float3 panel=emission_weight*beta*ti_panels(receiver,receiver_n,-view,min(distance,free_path),prev_pdf,atom,v);
            radiance+=panel;
#if TI_RESTIR_PT
            endpoint=panel;
#endif
        }
#endif
        beta*=ti_beer(v,min(distance,free_path),false);
        if(!volume && !found){
            if(config.x!=0u){
                float3 sky_light=ti_sky_miss(beta,-view,atom,prev_pdf,receiver,receiver_n);
                radiance+=sky_light;
#if TI_NEE_FEEDBACK
                if(!atom)ti_at_offer(p,2u*bounce+1u,settings.region.z-1u,sky_light);
#endif
#if TI_RESTIR_PT
                endpoint+=sky_light;
#endif
            }
#if TI_RESTIR_PT
            if(pt_surface && bounce>0u)
                ti_pt_offer(signals.pt,p,2u*bounce-1u,endpoint,endpoint*fraction,survival,
                            ti_pt_escape(link,-view,prev_pdf,atom));
#endif
            break;
        }
        uint2 face=uint2(hit.obj,hit.prim);
        TiScatter x=(TiScatter)0;
#if TI_DECODED_AXIS
        float3 receiver_axis=0;
#endif
        float3 dn[2],departure=0;
#if TI_RESTIR_PT
        float3 anchor_plane=0;
#endif
        TiLobes l=(TiLobes)0;
        float eta=1;
        float2 pair_u=ti_path_sample(p,domains.y,bounce,index);
        if(volume){
#if TI_RTXPT
            signals.rr_branch=0u;
#endif
#if TI_VCM
            // Surface connections never replace a phase-function vertex.
            reserved=0;prior_connectable=false;
#endif
            if(bounce>settings.features.y)break;
            beta*=v.albedo;
            hit.position=origin-view*free_path;
            hit.normal=view;
            face=uint2(~0u,~0u);
#if TI_NEE_FEEDBACK
            ti_at_vertex(bounce,true);
#endif
            TiConnection c=ti_connect(hit,true,true,p,bounce,index,(TiLobes)0,0);
            x.pdf=0.079577471546f;
            if(c.weight>0){
                float3 direct=beta*x.pdf*ti_incident(c,x.pdf,v);
#if TI_NEE_FEEDBACK
                ti_at_offer(p,2u*bounce,c.key,direct);
#endif
                radiance+=direct;
            }
            x.dir=ti_phase_direction(pair_u);
            x.spread=1;
            origin=hit.position;
        }else{
#if !TI_DISTANT_PATH
            bool registered;
            float3 le=ti_mesh_emission(hit,-view,prev_pdf,atom,receiver,receiver_n,registered);
            radiance+=emission_weight*beta*le;
#if TI_NEE_FEEDBACK
            if(registered && !atom)ti_at_offer(p,2u*bounce+1u,ti_at_hit_id,emission_weight*beta*le);
#endif
#endif
            float4 m[16],uv;
            if(!ti_path_material(hit,view,cone.x,frame,dn,m,uv,departure,TI_INLINE_PATH||TI_LOCAL_RESUME||bounce>0u)){
                valid=false;
                break;
            }
#if TI_RESTIR_PT
            anchor_plane=departure;
#endif
#if !TI_ROUGH_BASE && !TI_DISTANT_PATH
            departure=0;
#endif
#if !TI_DISTANT_PATH
#if TI_RESTIR_PT
            // Panels and the mesh or sky hit of the same BSDF draw
            // are one terminal candidate. Primary emission is deterministic.
            if(pt_surface && bounce>0u){
                endpoint+=beta*(registered?le:m[2].rgb*m[2].w);
                if((uint(m[1].w)&2u)!=0u)endpoint+=beta*m[0].rgb;
                TiPtLink terminal_link=link;
                if(TI_RAW(3).z==0u)
                    terminal_link=ti_pt_link(link,signals.pt.surface,hit,incoming,0.159154943f,anchor_plane,view,bounce);
                ti_pt_offer(signals.pt,p,2u*bounce-1u,endpoint,endpoint*fraction,survival,terminal_link);
            }
#endif
            if(!registered)radiance+=beta*m[2].rgb*m[2].w;
            if(TI_FIRST_HIT(bounce))signals.emission=beta*(registered?le:m[2].rgb*m[2].w);
            if((uint(m[1].w)&2u)!=0u){
                radiance+=beta*m[0].rgb;
#if TI_RTXPT
                if(signals.rr_branch>=ti_rr_tracking)ti_rr_receiver(p,hit.t,true,signals);
                if(TI_FIRST_HIT(bounce) && index==0u){
                    uint2 row=uint2(0,settings.region.y);
                    float2 flow=ti_rtxpt_project(p,float4(hit.position+ti_rtxpt_delta(hit),1),0);
                    secondary_out[p+row]=float4(0,0,0,ti_rtxpt_depth(hit.position));
                    secondary_out[p+3*row]=float4(flow,0,0);
                }
#endif
                if(TI_FIRST_HIT(bounce))signals.emission+=beta*m[0].rgb;
                break;
            }
#endif
#if !TI_TERMINAL_VISIBILITY
            if(bounce>settings.features.y){
#if TI_RTXPT
                if(signals.rr_branch>=ti_rr_tracking)ti_rr_receiver(p,hit.t,true,signals);
#endif
                break;
            }
#endif
#if TI_SURFACE_ONLY
            m[8].w=0;
#endif
            TiInterface boundary=ti_surface_boundary(media,hit.obj,m[14].z>0,max(1.0f,m[3].z),m[8].w>0,m[1].w);
#if TI_RESTIR_PT
            pt_surface=pt_surface && media.depth==0u && boundary.op==0u;
#endif
            l=ti_material_lobes(m,hit.normal,view,boundary);
#if TI_RTXPT
            if(signals.rr_branch>=ti_rr_tracking)
                ti_rr_receiver(p,hit.t,m[1].y>=0.04f || l.diffuse+l.back+l.sheen>1e-5f,signals);
#endif
#if TI_FRAME_CACHE
            // Leave the camera response, glossy highlights, transmission
            // and medium boundaries on the independent path. A miss keeps
            // the original ray, sample addresses and entire bounce budget.
            float alpha2=l.alpha.x*l.alpha.y;
            if(bounce==0u)seed.specular=m[1].x>0.5f || alpha2<0.0016f || m[8].z>0 || m[8].w>0;
            if(bounce==1u && !seed.specular && !atom && media.depth==0u &&
               ti_frame_diffuse(m,l) && all(beta>1e-5f)){
                uint material=objects.Load(88+80*hit.obj);
                if(TI_FRAME_SEED!=0){
                    seed.position=hit.position;
                    seed.normal=l.n;
                    seed.material=material;
                    seed.prefix=radiance;
                    seed.throughput=beta;
                }else{
                    float3 suffix;
                    if(ti_frame_lookup(hit.position,l.n,material,suffix)){
                        radiance+=beta*suffix;
                        break;
                    }
                }
            }
#endif
#if !TI_STANDALONE && !TI_FILM_SINGLE
            // can branch on an indirect glossy interface.
            // Decide before drawing any outgoing direction or emitter here.
            // Never condition the branching factor on an observed bright hit.
            if(bounce==1u && TI_RAW(5).w!=0u && any(fraction>0) &&
                max(m[1].x,m[8].z)>0 && max(l.alpha.x,l.alpha.y)<0.25f)
                signals.split=true;
#endif
            float3 matte;
            if(TI_FIRST_HIT(bounce)){
                ti_primary_guides(p,index,hit,view,m,l,media,boundary,dn,signals);
            }
#if TI_GUIDING || TI_PHOTONS
            float4 proposal=0,alternate=0;
            // World-space photons also guide receivers behind transparent
            // interfaces. Screen-space history belongs to the primary only.
#if TI_PHOTONS
            proposal=ti_photon_guide(hit,l);
#endif
#if TI_GUIDING
                // Screen history was already consumed by the training pass.
                // Avoid refitting the same nine taps on every camera sample.
            if(proposal.w==0 && bounce<2u && ti_wants_guide(TI_RAW(17).y!=0u,l.diffuse,l.glass,l.back,max(beta.x,max(beta.y,beta.z))))
                proposal=ti_world_guide(hit,l,ti_fine_probe(index,p,bounce),alternate);
#endif
#endif
#if TI_VCM
            bool eligible=ti_connectable(l,media);
            if(prior_connectable)reserved+=ti_vm_share+(eligible?ti_vc_share:0);
            prior_connectable=eligible;
            if(eligible && bounce<settings.features.y){
                float3 via_matte;
                radiance+=beta*ti_vertex_estimate(hit,l,m,view,p,bounce,index,via_matte);
                if(TI_FIRST_HIT(bounce))signals.diffuse+=beta*via_matte;
            }
#endif
#if TI_NEE_FEEDBACK
            ti_at_vertex(bounce,false);
            TiAtGuide lightGuide=ti_at_guide(hit.position,l);
#endif
            float local_weight=1.0f;
            TiConnection c=(TiConnection)0;
#if TI_RESTIR_PT
            float nee_pdf=0;
#endif
#if TI_INLINE_PATH
            bool transmit=l.glass>0||m[10].w>0;
#if TI_DECODED_AXIS
            // The resumed hit gets its normal in ti_path_material. Use that
            // same normal for the light draw and complementary sky MIS.
            receiver_axis=(TI_RAW(17).x!=0u && transmit)?0:hit.normal;
#endif
#endif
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
#if TI_INLINE_PATH
                {
                    c=ti_propose(hit,false,transmit,p,bounce,index,l,view);
                }
#elif TI_DISTANT_PATH && TI_STANDARD && TI_SURFACE_ONLY
                // Keep the draw, density and MIS intact. Only visibility
                // for an identically zero response can be discarded.
                c=ti_propose(hit,false,l.glass>0||m[10].w>0,p,bounce,index,l,view);
                if(c.weight>0){
                    if(ti_lit_side(hit.normal,l.n,c.ray.direction,m[10].w))
                        c.weight*=ti_light_visibility(hit.position,face,c.ray,departure);
                    else c.weight=0;
                }
#else
                c=ti_connect(hit,false,l.glass>0||m[10].w>0,p,bounce,index,l,view,departure);
#endif
            }
#if TI_DEFER_VISIBILITY
            float3 nee=0;
#endif
#if TI_VISIBILITY_FIRST
            bool lit=c.weight>0;
            if(lit){
                lit=ti_lit_side(hit.normal,l.n,c.ray.direction,m[10].w);
                if(lit)lit=ti_light_visibility(hit.position,face,c.ray,departure)>0.0f;
            }
            if(lit){
#else
            if(c.weight>0){
#endif
                float3 d=c.ray.direction;
                TiVolume outgoing=v;
                if(dot(d,hit.normal)<0 && boundary.op!=0u){
                    TiMedia other=media;
                    if(ti_cross(other,boundary,hit.obj))outgoing=ti_volume(other);
                }
#if TI_NEE_FEEDBACK
                float density=c.scatter_pdf;
#else
                float density=ti_bsdf_pdf(l,view,d,hit.normal);
#endif
#if TI_GUIDING || TI_PHOTONS
                density=ti_guided_pdf(proposal,alternate,d,density);
#elif TI_NEE_FEEDBACK
                density=ti_at_pdf(lightGuide,d,density);
#endif
#if TI_VCM
                if(c.ray.density>0 && c.ray.distance_to_light<3e38f)
                    local_weight*=ti_camera_share(reserved,bounce);
#endif
#if TI_RESTIR_PT
                nee_pdf=density;
#endif
                float3 li=local_weight*ti_incident(c,density,outgoing);
                float3 contribution=beta*li*ti_response(m,l,hit.normal,view,d,false,matte);
#if TI_DEFER_VISIBILITY
                nee=contribution;
#else
#if TI_INLINE_PATH
#if TI_VISIBILITY_FIRST
                float visibility=any(contribution>0)?1.0f:0.0f;
#else
                // Resolve angular response, material, IES and attenuation
                // before issuing a shadow ray. Never prune by brightness.
                float visibility=0;
                if(any(contribution>0))visibility=ti_light_visibility(hit.position,face,c.ray,departure);
#endif
                contribution*=visibility;
                matte*=visibility;
#endif
#if TI_NEE_FEEDBACK
                ti_at_offer(p,2u*bounce,c.key,contribution);
#endif
                radiance+=contribution;
#endif
                if(TI_FIRST_HIT(bounce))signals.diffuse+=beta*li*matte;
#if TI_RESTIR_PT && !TI_DEFER_VISIBILITY
                // The resolved sun has a separate RR guide. Resample the
                // stochastic continuation, never this deterministic term.
                if(pt_surface){
                    TiPtLink join=ti_pt_link(link,signals.pt.surface,hit,incoming,nee_pdf,anchor_plane,view,bounce);
                    ti_pt_offer(signals.pt,p,2u*bounce,contribution,bounce==0u?beta*li*matte:contribution*fraction,survival,ti_pt_light(join,c));
                }
#endif
            }
            float2 choices=ti_path_sample(p,domains.x,bounce,index);
            // Four-way fanout stratifies the Fresnel decision with a common
            // random rotation. Correlate no other suffix dimensions.
            if(signals.split && bounce==1u && TI_RAW(5).w==3u)
                choices.y=frac(ti_path_sample(p,domains.x,bounce,index&0x3fffffffu).y+0.25f*float(index>>30u));
#if TI_GUIDING || TI_PHOTONS
            x=ti_guided_sample(proposal,alternate,l,hit.normal,view,pair_u,choices);
            if(TI_FIRST_HIT(bounce))signals.proposal=x.dir;
#else
#if TI_ROUGH_BASE && (((!defined(__spirv__) || TI_FUSED_LOCAL) && TI_LOCAL_CONE && TI_SINGLE_CUTOUT))
            x=ti_sample_bsdf(l,hit.normal,view,pair_u,choices,true);
#elif TI_STRATIFY_GLASS && !TI_ROUGH_BASE
            // Use separate bits of a randomized 2x2 net for the first two
            // Fresnel choices. Each complete quad and each group of four
            // samples covers all bit pairs. No branch depends on a guide.
            bool balanced=bounce<2u && l.glass==1 && l.eta!=1 && m[1].y<0.04f;
            if(balanced){
                uint key=ti_pcg(settings.options.x^ti_pcg(settings.region.w)^ti_pcg(index>>2u));
                key=ti_pcg(ti_pcg(key^(p.x>>1u))^(p.y>>1u));
                uint stripe=(p.x&1u)|((p.y&1u)<<1u);
                uint rank=stripe^(stripe>>1u)^key^index;
                choices.y=0.5f*(float((rank>>bounce)&1u)+choices.y);
            }
            float correction;
#if TI_NEE_FEEDBACK
            x=ti_at_sample(lightGuide,l,hit.normal,view,pair_u,choices,balanced,correction);
#else
            x=ti_sample_lobe(l,hit.normal,view,pair_u,choices,false,balanced,correction);
#endif
#elif TI_NEE_FEEDBACK
            float unused;
            x=ti_at_sample(lightGuide,l,hit.normal,view,pair_u,choices,false,unused);
#else
            x=ti_sample_bsdf(l,hit.normal,view,pair_u,choices);
#endif
#endif
#if TI_DEFER_VISIBILITY
            // Evaluate both responses before tracing visibility so the
            // material does not stay live across traversal. A rejected
            // continuation still contributes its direct illumination.
            float3 f=0;
            if(x.pdf>0)f=ti_response(m,l,hit.normal,view,x.dir,x.delta!=0u,matte);
            if(any(nee>0))nee*=ti_light_visibility(hit.position,face,c.ray,departure);
#if TI_NEE_FEEDBACK
            ti_at_offer(p,2u*bounce,c.key,nee);
#endif
            radiance+=nee;
#if TI_RESTIR_PT
            if(pt_surface){
                TiPtLink join=ti_pt_link(link,signals.pt.surface,hit,incoming,nee_pdf,anchor_plane,view,bounce);
                ti_pt_offer(signals.pt,p,2u*bounce,nee,bounce==0u?signals.diffuse:nee*fraction,survival,ti_pt_light(join,c));
            }
#endif
            if(x.pdf<=0)break;
#else
            if(x.pdf<=0)break;
            float3 f=ti_response(m,l,hit.normal,view,x.dir,x.delta!=0u,matte);
#endif
            if(TI_FIRST_HIT(bounce)){
                fraction=saturate(matte/max(1e-30f,f));
                primary=radiance;
            }
#if TI_RESTIR_PT
            if(pt_surface){
                link=ti_pt_link(link,signals.pt.surface,hit,incoming,x.delta==0u?x.pdf:-1,anchor_plane,view,bounce);
                incoming=ti_pt_edge(hit.normal,l,x);
            }
#endif
#if TI_RTXPT
            ti_rr_scatter(x,m[1].y,signals);
#endif
            beta*=f/x.pdf;
#if TI_STRATIFY_GLASS && !TI_ROUGH_BASE
            beta*=correction;
#endif
            if(x.through!=0u && !ti_cross(media,boundary,hit.obj)){valid=false;break;}
            origin=ti_scatter_origin(hit,x.through!=0u,m[8].w>0,view,bounce>0u && media.depth>0u);
            eta=x.through!=0u && l.thin==0u?l.eta:1;
        }
        if(!any(beta>0))break;
#if TI_ROULETTE
        // Continuations from shaded indirect vertices get one independent
        // draw per outgoing segment, before observing its next hit.
        // Protect each transmission through a stack independently. The
        // next scatter makes a new decision, including after a queue cut.
        if(bounce>=1u && !x.glass_transmission){
            float p_continue=ti_survival(beta);
            uint key=ti_pcg(settings.options.x^0xcef01327u^settings.region.w);
            key=ti_pcg(ti_pcg(ti_pcg(key^p.x)^p.y)^index);
            if(ti_unit(ti_pcg(key^bounce))>=p_continue)break;
            beta/=p_continue;
#if TI_RESTIR_PT
            survival*=p_continue;
#endif
        }
#endif
        TiHit target;
#if TI_LOCAL && !TI_LOCAL_RESUME
        // Keep correlated branches together. The sparse adaptive tail is
        // already compacted. Both must resolve the hit even at the cut.
        bool keep_inline=signals.split;
#if TI_COMPACT
        keep_inline=keep_inline || index!=settings.options.w;
#endif
#endif
        uint enclosing=~0u;
#if !TI_SURFACE_ONLY
        if(!volume && media.depth>0u)enclosing=media.ids[ti_media_top(media.depth)];
#endif
#if TI_TERMINAL_VISIBILITY
        // Continue to apply closest-ray alpha cutoffs and self-hit rejection.
        // A miss still needs the original sky and MIS evaluation.
        bool terminal=bounce==settings.features.y;
        bool visibility_only=terminal;
        found=ti_trace_from(origin,x.dir,0,3.402823466e38f,255u,face,enclosing,target,departure,visibility_only);
        if(found && terminal){
            signals.segments=float(bounce+2u);
            break;
        }
#else
        found=ti_trace_from(origin,x.dir,0,3.402823466e38f,255u,face,enclosing,target,departure);
#endif
#if TI_ROULETTE && TI_FILTERED_PATH && TI_SURFACE_ONLY && !TI_LOCAL && !TI_FRAME_CACHE
        if(bounce==0u && found && x.delta==0u && TI_RAW(4).y!=0u){
            float survive=ti_first_receiver(p,index,beta);
            if(survive==0){
                signals.segments=2.f;
                signals.distance=min(65504.f,target.t);
                break;
            }
            beta/=survive;
#if TI_RESTIR_PT
            survival*=survive;
#endif
        }
#endif
#if !TI_RESOLVE_AT_MATERIAL
#if TI_LOCAL && !TI_LOCAL_RESUME && ((TI_STANDARD && (TI_NO_MAPS || TI_ROUGH_BASE)) || TI_LINEAR_MAPS)
        // No differential needs the next normal before the split.
        if(found && (bounce!=TI_LOCAL_SPLIT || keep_inline))ti_resolve_geometry(target,x.dir,true);
#else
        if(found)ti_resolve_geometry(target,x.dir,true);
#endif
#endif
#if (!TI_STANDARD || !TI_NO_MAPS) && !TI_LINEAR_REPEAT && !TI_LINEAR_MAPS
        if(found){
            cone=ti_advance_cone(cone,target.t,x.spread,eta);
#if TI_ROUGH_BASE
            // Only delta events propagate differentials. A rough
            // reflection or diffuse transmission retains the ray cone.
            frame=(TiFootprint)0;
#else
            if(volume)frame=(TiFootprint)0;
            else frame=ti_scattered_frame(frame,view,l,dn,x,target);
#endif
        }
#endif
#if TI_DIRECT_ESCAPE
        // In this surface-only path there is no volume or finite light on
        // the open segment. Consume the previous vertex's MIS inputs here
        // instead of carrying them and the missed lanes around the loop.
        if(!found){
            signals.segments=float(bounce+2u);
            if(bounce==0u)signals.distance=65504.0f;
            if(config.x!=0u){
                float3 sky_light=ti_sky_miss(beta,x.dir,x.delta!=0u,x.pdf,
                    hit.position,ti_proposal_axis(hit,false));
                radiance+=sky_light;
#if TI_NEE_FEEDBACK
                if(x.delta==0u)ti_at_offer(p,2u*bounce+3u,settings.region.z-1u,sky_light);
#endif
#if TI_RESTIR_PT
                if(pt_surface)ti_pt_offer(signals.pt,p,2u*bounce+1u,sky_light,sky_light*fraction,
                                          survival,ti_pt_escape(link,x.dir,x.pdf,x.delta!=0u));
#endif
            }
            break;
        }
#else
        receiver=hit.position;
#if TI_DECODED_AXIS && (TI_INLINE_PATH)
        receiver_n=receiver_axis;
#else
        receiver_n=ti_proposal_axis(hit,volume);
#endif
#endif
#if TI_NEE_FEEDBACK
        // Some schedules postpone hit interpolation until after the split.
        if(found){
#if (!TI_STANDARD || !TI_NO_MAPS) && !TI_LINEAR_REPEAT && !TI_LINEAR_MAPS
            ti_at_scatter(target.t,cone.x);
#else
            ti_at_scatter(target.t,target.t*x.spread);
#endif
        }
#endif
        hit=target;
        view=-x.dir;
        prev_pdf=x.pdf;
        atom=x.delta!=0u;
#if TI_LOCAL && !TI_LOCAL_RESUME
        // Misses finish here, including free-flight events in a medium.
#if TI_PRIMARY_QUEUE
        signals.distance=found?min(65504.0f,hit.t):65504.0f;
#endif
        if(bounce==TI_LOCAL_SPLIT && found && !keep_inline){
#if TI_RTXPT
            if(index==0u)ti_rr_suspend(p,signals);
#endif
#if TI_NEE_FEEDBACK
            ti_at_suspend(p);
#endif
            ti_local_save(p,hit,view,beta,radiance,cone,atom,receiver,receiver_n,
                prev_pdf,frame,origin,media,
                signals,primary,fraction
#if TI_VCM
                ,reserved,prior_connectable
#endif
            );
            pending=true;
            return 0;
        }
#endif
#if TI_WAVEFRONT
        // Sort only populated first extensions. Misses (including paths
        // inside a medium) finish locally. The sparse tail stays in registers.
        if(!TI_SORTED || (bounce==0 && found && settings.features.y>0)){
#if TI_RTXPT
        if(index==0u)ti_rr_suspend(p,signals);
#endif
        ti_suspend(id,hit,found,origin,view,beta,radiance,prev_pdf,atom,media,receiver,receiver_n,
            cone,frame,signals,primary,fraction);
        pending=true;
        return 0;
        }
#endif
#if TI_PRIMARY_QUEUE && !TI_LOCAL_RESUME
        // At this cut every surviving hit was queued. Resolve the sky
        // miss using the same MIS weight as the next loop iteration.
        if(config.x!=0u){
            float3 sky_light=ti_sky_miss(beta,-view,atom,prev_pdf,receiver,receiver_n);
            radiance+=sky_light;
#if TI_NEE_FEEDBACK
            if(!atom)ti_at_offer(p,2u*bounce+3u,settings.region.z-1u,sky_light);
#endif
        }
    }while(false);
#else
    }
#endif
#if TI_PRIMARY_QUEUE && TI_LOCAL_RESUME
    ti_finish_guides(local_address,signals,primary,fraction);
#endif
#if TI_FRAME_SEED
    if(valid && all(seed.throughput>0))ti_frame_insert(seed,radiance);
#endif
    signals.diffuse+=fraction*(radiance-primary);
#if TI_GUIDING
    float3 indirect=fraction*(radiance-primary);
    if(index==0u && valid && all(isfinite(indirect)))
        guide_out[p]=float4(signals.proposal,max(0,ti_luma(indirect)));
#endif
    return radiance;
}
