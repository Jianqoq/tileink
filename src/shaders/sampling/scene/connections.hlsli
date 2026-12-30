// Balance direct samples with actual BSDF hits. NEE-AT selects
// an emitter for next-event estimation only. A BSDF ray sees every emitter,
// even when NEE-AT selected a different source. Joint MIS includes the
// same NEE-AT source probability in both weights, never in radiance itself.
float3 ti_base_environment(float3 direction){
    if(TI_RAW(0).x==0u)return 0;
    return TI_LOAD(sky,ti_sky_pixel(direction,settings.sky_extent.x,settings.sky_extent.y)).rgb;
}
#if TI_POINT_PROGRAM
float3 ti_environment(float3 direction){
    return ti_program_sky(direction,ti_base_environment(direction));
}
float3 ti_camera_background(float3 origin,float3 direction){
    float3 weight=1,light=0;
    ti_program_segment(ti_program_camera(),true,origin,direction,3.402823466e38f,0,0,weight,light);
    return light+weight*ti_environment(direction);
}
#else
#define ti_environment(direction) ti_base_environment(direction)
#define ti_camera_background(origin,direction) ti_environment(direction)
#endif
float3 ti_mesh_emission(TiHit h,float3 dir,float pdf,bool atom,float3 receiver,float3 n,out bool registered){
    registered=false;
#if TI_SKY_ONLY || TI_DISTANT
    // No mesh is registered in the emitter list. The caller still adds
    // local material emission for every unregistered hit.
    return 0;
#else
    uint4 info=TI_RAW(1);
    uint block=h.obj>>6u;
    // The tail contains ranges, not masks. Guard its boundary before indexing.
    if(block>=info.w)return 0;
    uint4 page=TI_RAW(info.z+block);
    uint2 half_page=(h.obj&32u)!=0u?page.yw:page.xz;
    uint bit=1u<<(h.obj&31u);
    if((half_page.x&bit)==0u)return 0;
    uint rank=countbits(half_page.x&(bit-1u));
    uint2 range=TI_RAW(info.z+half_page.y+rank).xy;
    if(h.prim>=range.y)return 0;
    registered=true;
#if TI_PATH_SHEETS
    if(pdf<0)return 0;
#endif
    uint k=range.x+h.prim;
#if TI_NEE_FEEDBACK
    ti_at_hit_id=k;
#endif
    float4 e=TI_LOAD(emitters,ti_emitter_at(k,0));
    float3 u=TI_LOAD(emitters,ti_emitter_at(k,2)).xyz;
    float3 v=TI_LOAD(emitters,ti_emitter_at(k,3)).xyz;
    float projected=-dot(dir,cross(u,v))*0.5f;
    if(e.w==5)projected=abs(projected);
    if(projected<=0)return 0;
    e.rgb*=ti_emitter_modulation(TI_LOAD(emitters,ti_emitter_at(k,4)),h.uv);
    return e.rgb*ti_coverage(h.obj,h.prim,h.uv,false)*(atom?1:ti_power(pdf,ti_source_mass(k,receiver,n)*h.t*h.t/projected));
#endif
}
// Analytic panels are absent from the TLAS. Trace the complementary ray
// against their compact index list without reselecting a random emitter.
float3 ti_panels(float3 pos,float3 n,float3 dir,float distance,float pdf,bool atom,TiVolume medium){
#if TI_PATH_SHEETS
    if(pdf<0)return 0;
#endif
    uint4 info=TI_RAW(3);
    float3 sum=0;
    [loop]for(uint i=0;i<info.z;i++){
        uint key=TI_RAW(info.y+i).x;
        float t;float2 uv;
        float density=ti_emitter_pdf(key,3u,pos,dir,t,uv);
        if(t>0 && t<distance)
            sum+=TI_LOAD(emitters,ti_emitter_at(key,0)).rgb*ti_beer(medium,t,false)*(atom?1:ti_power(pdf,density*ti_source_mass(key,pos,n)));
    }
    return sum;
}
// Reuse the decoded thin-sheet flag for light selection and the
// matching escape weight. A separate shadow queue has no material here.
#if TI_ATLAS_DIELECTRIC || ((defined(__spirv__) || TI_LOCAL_SUN_SPLIT) && TI_SINGLE_SUN && TI_NO_GLASS)
#define TI_DECODED_AXIS 1
#endif
// The same proposal axis must be reconstructible in the shadow queue
// without resampling textures. A transmitting palette can illuminate both
// sides. Never discard rear-facing light clusters for such receivers.
float3 ti_proposal_axis(TiHit h,bool volume){
#if TI_STANDARD && TI_NO_TRANSMISSION && TI_SURFACE_ONLY
    // The palette guarantees zero transmission on both material rows.
    // Neither the draw nor the complementary hit needs another lookup.
    return h.normal;
#else
    if(TI_RAW(17).x==0)return h.normal;
    if(volume)return 0;
    uint row=objects.Load(88+80*h.obj);
    if(row>=TI_ROWS(0).y)return h.normal;
    if(read_image(0,int2(8,row)).z>0 || read_image(0,int2(10,row)).w>0)return 0;
    return h.normal;
#endif
}
float ti_sky_mixture(float3 d,float3 axis,float pdf,bool miss=false){
#if TI_CDF_TREE
    return pdf;
#else
    if(TI_RAW(17).x==0 || !any(axis!=0))return pdf;
    // The compute producer contracts this cosine differently on a BSDF
    // miss and a direct sky draw. Keep their respective FP32 orders.
#if TI_ORDERED_MATH && !TI_SIGNALS
    float cosine=miss?ti_rg_incidence(d,axis):dot(d,axis);
#else
    float cosine=dot(d,axis);
#endif
    return lerp(pdf,saturate(cosine)*0.31830988618f,asfloat(TI_RAW(22).z));
#endif
}
TiEmitterRay ti_environment_draw(uint key,float2 u,float3 axis){
    TiEmitterRay r=(TiEmitterRay)0;
#if TI_SKY_QUADS
    float4 patch=TI_LOAD(emitters,ti_emitter_at(key,1));
    float2 uv=patch.xy+u*patch.z;
    r.direction=ti_sky_rotate(ti_env_direction(uv),settings.sky_rotation.xyz);
    r.density=patch.w;
    r.emission=TI_LOAD(emitters,ti_emitter_at(key,0)).rgb;
    r.distance_to_light=3.402823466e38f;
    r.endpoint=uint2(~0u,~0u);
    r.cone=1.0f;
#else
    // A two-sided receiver uses the same sky draw with no cosine term.
    float mix_cos=TI_RAW(17).x!=0u && any(axis!=0)?asfloat(TI_RAW(22).z):0;
    if(u.x<mix_cos){
        float s,c;
        sincos(6.28318530718f*u.y,s,c);
        float3 t=ti_axis(axis);
        r=(TiEmitterRay)0;
        r.endpoint=uint2(~0u,~0u);
        float radius2=u.x/max(mix_cos,1e-20f);
        r.direction=sqrt(radius2)*(c*t+s*cross(axis,t))+sqrt(saturate(1-radius2))*axis;
        r.emission=ti_base_environment(r.direction);
        r.distance_to_light=3.402823466e38f;
        r.cone=1;
        r.density=ti_sky_density(r.direction);
    }else{
        if(mix_cos!=0)u.x=(u.x-mix_cos)/(1-mix_cos);
        r=ti_light_ray(key,6u,float3(0,0,0),u-0.5f);
    }
    r.density=ti_sky_mixture(r.direction,axis,r.density);
#endif
    return r;
}
// The same direct-light proposal also weights an escaping BSDF sample.
// Keep its sidedness even when a per-face material overrides the instance.
struct TiConnection {
    TiEmitterRay ray;
    float weight,mass;
    float3 shadow_lift;
#if TI_PATH_SHEETS
    float3 sheet_emission;
#endif
    // Competing direct sky probability on a continuation miss.
    uint id;
#if TI_NEE_FEEDBACK
    uint key;
#endif
#if TI_NEE_FEEDBACK
    float scatter_pdf;
#endif
};
TiConnection ti_light_candidate(TiHit h,bool volume,bool transmit,float3 shading,float3 axis,uint key,float weight,float2 uv){
    TiConnection c=(TiConnection)0;
#if TI_SKY_ONLY
    // Keep the original HDRI distribution, rotation, cosine mixture and MIS.
    const uint kind=6u;
#else
    uint kind=uint(TI_LOAD(emitters,ti_emitter_at(key,0)).w);
#endif
    c.mass=TI_RAW(17).x!=0u?rcp(weight):1;
#if TI_NEE_FEEDBACK
    c.key=key;
#endif
#if TI_CONNECTION_PROFILE
    c.id=kind==6u?0u:uint(TI_LOAD(emitters,ti_emitter_at(key,4)).x);
#endif
#if !TI_CDF_TREE
#if TI_SKY_SUFFIX
    // Use the same contiguous suffix as ti_sky_patch. The branch can
    // execute before the emitter type arrives from the texture.
    [branch]if(key>=settings.region.z-TI_ENV_COUNT)
#else
    if(kind==6u)
#endif
        c.ray=ti_environment_draw(key,uv,axis);
    else
#endif
#if TI_NEE_FEEDBACK
        c.ray=ti_light_ray(key,kind,h.position,uv-0.5f,true,true);
#else
        c.ray=ti_light_ray(key,kind,h.position,uv-0.5f);
#endif
#if TI_POINT_PROGRAM
    // Use the same radiance for NEE and BSDF misses. The original sky
    // distribution remains a proposal, with its original evaluation PDF.
    if(kind==6u)c.ray.emission=ti_program_sky(c.ray.direction,c.ray.emission);
#endif
    // A grazing opaque candidate can lie between the geometric and
    // shading hemispheres. Validate the selected one on the smooth patch.
    if(c.ray.distance_to_light>0 && c.ray.cone>0 && any(c.ray.emission>0) &&
       (volume||transmit||dot(h.normal,c.ray.direction)>0||dot(shading,c.ray.direction)>0))
        c.weight=weight;
    return c;
}
void ti_connection_terminator(TiHit h,bool volume,bool transmit,inout TiConnection connection){
    [branch]if(volume || transmit || connection.weight<=0 || dot(h.normal,connection.ray.direction)>0)return;
    connection.shadow_lift=ti_smooth_shadow_lift(uint2(h.obj,h.prim),h.uv,h.normal,connection.ray.direction);
    if(!any(connection.shadow_lift!=0))connection.weight=0;
}
float3 ti_connection_normal(TiHit h,TiLobes lobes,TiConnection connection){
    return any(connection.shadow_lift!=0)?lobes.n:h.normal;
}
// Retain the original draw for its BSDF, attenuation and MIS. Transform
// the visibility segment alone, preserving the finite emitter endpoint.
TiEmitterRay ti_connection_shadow(TiConnection connection){
    TiEmitterRay segment=connection.ray;
    if(any(connection.shadow_lift!=0) && segment.distance_to_light<3e38f){
        float3 delta=segment.distance_to_light*segment.direction-connection.shadow_lift;
        segment.distance_to_light=length(delta);
        if(segment.distance_to_light>0)segment.direction=delta/segment.distance_to_light;
    }
    return segment;
}
float ti_connection_visibility(TiHit h,uint2 face,TiConnection connection,float3 departure){
    TiEmitterRay segment=ti_connection_shadow(connection);
    if(segment.distance_to_light<=0)return 0;
    return ti_light_visibility(h.position+connection.shadow_lift,face,segment,departure);
}
#if TI_SURFACE_OFFSET
float ti_offset_connection_visibility(TiHit h,TiConnection connection){
    // Rays departing the estimated smooth patch can cross the source
    // primitive. Use endpoint-aware traversal for those rare directions.
    [branch]if(any(connection.shadow_lift!=0))
        return ti_connection_visibility(h,uint2(h.obj,h.prim),connection,h.normal);
    return ti_surface_visibility(h,connection.ray);
}
#endif
TiConnection ti_propose_at(TiHit h,bool volume,bool transmit,uint2 p,uint depth,uint index,uint frame,
                           TiLobes lobes,float3 view){
    if(settings.region.z==0u)return (TiConnection)0;
    // All candidates at this vertex use the same receiver and hemisphere.
#if TI_DECODED_AXIS
    // Neither transmission nor metalness varies with the texel. The
    // decoded flags match the material-row test in ti_proposal_axis.
    float3 axis=(TI_RAW(17).x!=0u && transmit)?0:h.normal;
#else
    float3 axis=ti_proposal_axis(h,volume);
#endif
    float2 uv=ti_vertex_sample(p,settings.layout_info.y,1u,depth,index,frame);
    float2 u=ti_vertex_sample(p,settings.layout_info.x,0u,depth,index,frame);
#if TI_NEE_FEEDBACK
    // Stratify over the active distributions. Candidates share one visibility
    // query. The reservoir changes only the contribution multiplier, never
    // the proposal mass used by the complementary BSDF estimator.
    TiConnection selected=(TiConnection)0;
    float sum=0, chosen=0;
    uint seed=ti_pcg(ti_at_pixel(p)^ti_pcg(frame)^ti_pcg(depth+0xb5297a4du)^(index*0x7feb352du));
#if TI_SHARC && TI_FRAME_SEED
    // Each available distribution contributes once to the sparse update.
    // Keep both the proposal mass and the actual stratum counts in MIS.
    uint spatialDraws=uint(ti_at_seed!=0u);
    uint localDraws=uint(ti_at_slots!=0u);
    uint draws=1u+spatialDraws+localDraws;
#else
#if TI_AT_PREFETCH
    TiAtBatch batch=ti_at_batch(u.y);
#endif
#ifdef TI_AT_DRAWS
    const uint draws=TI_AT_DRAWS;
#else
    const uint draws=5u;
#endif
    // Reserve one local draw for a light near the actual receiver when
    // possible. Small new lights can be absent from every screen-space vote.
    uint spatialDraws=uint(ti_at_seed!=0u);
    // A single tile draw cannot be replaced by the receiver draw:
    // BSDF MIS uses this tile's mass as long as ti_at_slots is nonzero.
    if(ti_at_slots==1u)spatialDraws=0u;
    uint localDraws=ti_at_slots!=0u?ti_at_slots-spatialDraws:0u;
#endif
    uint multiplicity=0;
    [loop]for(uint j=0u;j<draws;++j){
        // Choose the stratum by integer index. Float rounding at a boundary
        // must never change which PDF or draw count belongs to a sample.
        float2 choice=frac(u+float(j)*ti_at_step);
        float2 surface=frac(uv+float(j)*float2(0.75487767f,0.56984029f));
        bool spatial=j<spatialDraws;
        bool screen=!spatial && j<spatialDraws+localDraws;
        float weight;
#if TI_AT_PREFETCH && !(TI_SHARC && TI_FRAME_SEED)
        uint entry=batch.front.x;
        batch.front=uint3(batch.front.yz,batch.back.x);
        batch.back.x=batch.back.y;
        uint key=ti_at_resolve(choice.x,entry,batch.total,screen,spatial,weight);
#else
        uint key=ti_at_draw(choice,weight,screen,spatial);
#endif
        TiConnection candidate=ti_light_candidate(h,volume,transmit,lobes.n,axis,key,weight,surface);
        if(candidate.weight<=0)continue;
        TiEmitterRay ray=candidate.ray;
        float solid=ray.density>0?rcp(ray.density):
            (ray.distance_to_light>3e38f?1:rcp(max(1e-20f,ray.distance_to_light*ray.distance_to_light)));
        // A bright lamp outside a narrow reflection lobe can be a poor
        // proposal. The BSDF density is only a proxy here. Preserve support
        // even when this direction has zero continuation probability.
        bool grazing=!volume && !transmit && dot(h.normal,ray.direction)<=0;
        float response=volume?1.0f:ti_bsdf_pdf(lobes,view,ray.direction,grazing?lobes.n:h.normal);
        float peak=max(ray.emission.x,max(ray.emission.y,ray.emission.z));
        float score=peak*ray.cone*candidate.weight*solid*max(1e-4f,response);
        score=clamp(score,1e-20f,1e30f);
        sum+=score;
        float r=float(ti_pcg(seed+j)>>8u)*(1.0f/16777216.0f);
        if(chosen==0 || r*sum<score){
            chosen=score;
            selected=candidate;
            selected.scatter_pdf=grazing?0:response;
            multiplicity=spatial?1u:(screen?localDraws:draws-localDraws-spatialDraws);
        }
    }
    if(chosen>0){
        if(selected.ray.endpoint.x!=~0u){
            float2 bary=asfloat(selected.ray.endpoint);
            selected.ray.emission=TI_LOAD(emitters,ti_emitter_at(selected.key,0)).xyz;
            ti_mesh_endpoint(selected.key,bary,selected.ray);
            if(!any(selected.ray.emission>0))selected.weight=0;
        }
        ti_connection_terminator(h,volume,transmit,selected);
#if TI_HIT_DRIVEN && TI_SURFACE_OFFSET
        if(selected.weight<=0 || ti_offset_connection_visibility(h,selected)==0)
            return (TiConnection)0;
#endif
        // Score using the source distribution. Apply the balance
        // heuristic once, with the actual count of that source's draws.
        selected.mass=ti_at_mass(selected.key);
        // Include the world-cell stratum in the inner balance. The outer
        // BSDF comparison uses the same global + tile mass on both paths.
        float combined=selected.mass;
        if(spatialDraws!=0u){
            uint rec=ti_at_record(selected.key);
            if(ti_at_leader(selected.key,rec)+1u==ti_at_seed)
                combined+=rcp(float(ti_at_width(rec)));
        }
        if(selected.weight>0)selected.weight=(sum/chosen)/(float(multiplicity)*combined);
    }
    return selected;
#else
    uint key=0;
    float weight=1;
#if !TI_SINGLE_LIGHT
    if(settings.region.z>1u)key=ti_select_source(h.position,axis,u,weight);
#endif
    TiConnection selected=ti_light_candidate(h,volume,transmit,lobes.n,axis,key,weight,uv);
    ti_connection_terminator(h,volume,transmit,selected);
    return selected;
#endif
}
TiConnection ti_propose(TiHit h,bool volume,bool transmit,uint2 p,uint depth,uint index,TiLobes lobes,float3 view){
    return ti_propose_at(h,volume,transmit,p,depth,index,settings.region.w,lobes,view);
}
#if TI_PATH_SHEETS
// PBRT 4e §9.5 and Mitsuba thindielectric (D57, D59). Sum all internal
// returns of the parallel interfaces. Coverage and transmission are distinct:
// an uncovered fraction passes untinted and a solid boundary still blocks.
float3 ti_path_sheet_filter(uint2 id,float2 uv,float3 direction,float distance,float exterior,out float uncovered){
    float coverage=saturate(ti_coverage(id.x,id.y,uv,false));
    uncovered=1-coverage;
    if(coverage==0)return 1;
    uint row=objects.Load(88+80*id.x);
    if(row>=TI_ROWS(0).y)return 1-coverage;
#if !TI_POINT_PROGRAM
    float4 transmission=read_image(0,int2(8,row));
    if(transmission.z<=0 || transmission.w>0)return 1-coverage;
#endif
    TiHit hit=(TiHit)0;
    hit.obj=id.x; hit.prim=id.y; hit.uv=uv; hit.t=distance;
#if !TI_RESOLVE_AT_MATERIAL && !TI_DEFER_HIT_PLANE
    ti_resolve_geometry(hit,direction,true);
#endif
    TiFootprint footprint=(TiFootprint)0;
    float3 dn[2],plane;
    float4 m[16],tex;
    if(!ti_path_material(hit,-direction,0,footprint,dn,m,tex,plane,true) ||
       m[8].w>0 || m[8].z<=0)return 1-coverage;
    TiInterface thin=(TiInterface)0;
    thin.from_ior=exterior;
    thin.to_ior=max(1.f,m[3].z);
    TiLobes l=ti_material_lobes(m,hit.normal,-direction,thin);
    float F=ti_interface_f(l,saturate(dot(l.n,-direction)));
    return lerp(1,saturate(m[0].rgb)*(l.glass*(1-F)),coverage);
}
#endif
TiConnection ti_connect(TiHit h,bool volume,bool transmit,uint2 p,uint depth,uint index,TiLobes lobes,float3 view,float3 departure=0,float exterior=1){
    TiConnection c=ti_propose(h,volume,transmit,p,depth,index,lobes,view);
    if(c.weight>0){
        uint2 face=volume?uint2(~0u,~0u):uint2(h.obj,h.prim);
#if TI_PATH_SHEETS
        // Partition the straight edge by whether it traverses a dielectric
        // closure. Holes retain ordinary BSDF/NEE MIS. Explicit connection
        // integrates all covered, straight transmissions (Veach, §9).
        TiShadowSheet sheet;
        sheet.tint=1;
        sheet.exterior=exterior;
        sheet.uncovered=1;
        uint mask=settings.layout_info.z;
        TiEmitterRay segment=ti_connection_shadow(c);
        if(segment.distance_to_light<=0)c.weight=0;
        else if(mask!=0u)c.weight*=ti_trace_transmittance(h.position+c.shadow_lift,segment.direction,0,
            segment.distance_to_light,face,segment.endpoint,mask,departure,false,true,sheet);
        c.sheet_emission=c.ray.emission*max(0,sheet.tint-sheet.uncovered);
        c.ray.emission*=sheet.uncovered;
#else
        c.weight*=ti_connection_visibility(h,face,c,departure);
#endif
    }
    return c;
}
float3 ti_incident(TiConnection c,float pdf,TiVolume v){
    TiEmitterRay r=c.ray;
    // A finite analytic lamp has a solid-angle PDF but no intersectable
    // triangle for a competing BSDF path.
    float w=r.density>0?(r.direct_only?1.0f:ti_power(r.density*c.mass,pdf))/r.density:
        (r.distance_to_light>3e38f?1:rcp(r.distance_to_light*r.distance_to_light));
    float factor=w*c.weight*r.cone;
#if TI_PATH_SHEETS
    // Same source and directional proposal, with no competing continuation.
    float sheet_weight=r.density>0?rcp(r.density):w;
    float3 light=r.emission*factor+c.sheet_emission*(sheet_weight*c.weight*r.cone);
#if TI_CONNECTION_PROFILE
    light*=ti_profile(c.id,-r.direction);
#endif
    return light*ti_beer(v,r.distance_to_light,true);
#else
#if TI_CONNECTION_PROFILE
    factor*=ti_profile(c.id,-r.direction);
#endif
    return r.emission*factor*ti_beer(v,r.distance_to_light,true);
#endif
}
