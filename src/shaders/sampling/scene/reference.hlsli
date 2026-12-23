// Local and the single-volume integrator can release material data
// before traversal without extending a full nested-medium stack's lifetime.
// The direct encoder adds work after the continuation loop. Reject
// binary shadows before evaluating the full light response in that suffix.
#define TI_DEFER_VISIBILITY ((TI_GUIDE_SUFFIX && !TI_FILTER_SUFFIX) || TI_DENSE_LOCAL || (TI_STANDALONE && TI_DEFERRED && (TI_LOCAL || TI_SINGLE_SOLID)))
#ifndef TI_INLINE_PATH
#define TI_INLINE_PATH 0
#endif
#if TI_FILTER_OUTPUT && TI_DISTANT_PATH
#define TI_TRACE_CAMERA 1
#else
#define TI_TRACE_CAMERA TI_INLINE_PATH
#endif
#define TI_EARLY_ORIGIN (TI_DENSE_LOCAL && TI_STANDALONE && TI_SINGLE_SOLID)
// The distant, single-sample RR path has no queue or volume. All guide
// planes are final at the receiver unless direct sun still needs a slot.
#define TI_EARLY_RR_GUIDES (TI_DISTANT_PATH && TI_RR_OUTPUT && !TI_DAYLIGHT)
// A single binary cutout makes visibility zero or one, including thin
// sheets. In dense cutouts most light connections can be blocked. Test
// visibility before evaluating the direct BSDF and MIS in these kernels.
#if TI_SINGLE_CUTOUT && TI_LOCAL_CONE && TI_ROUGH_BASE && !TI_DEFER_VISIBILITY
#if !defined(__spirv__) || TI_FUSED_LOCAL || (TI_LOCAL_RESUME && TI_LOCAL_FIXED && TI_LOCAL_SINGLE && !TI_ROULETTE)
// The DXIL Path suffix already holds the filter output state. Computing
// its response first releases the material before shadow traversal.
#if !(TI_INLINE_PATH && TI_RR_OUTPUT && TI_FILTER_SUFFIX && !defined(__spirv__))
#define TI_VISIBILITY_FIRST 1
#endif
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

// Match the compute resolver's length and division, including at
// triangle boundaries. normalize(ray) uses a different rounding.
float ti_camera_length(float3 ray){
#if TI_INLINE_PRIMARY && TI_FUSED_LOCAL
    return sqrt(ti_rg_dot(ray,ray));
#else
    return length(ray);
#endif
}
// The camera matrix includes the raster sample's projection displacement.
float3 ti_camera_ray(float2 pixel,out float3 origin,out float far_t){
    uint reverse=TI_RAW(0).y;
    float2 clip=(pixel/settings.region.xy-0.5f)*float2(2,-2);
    float4 a=ti_unproject(float4(clip,float(reverse),float(1u-reverse)));
    float4 b=ti_unproject(float4(clip,float(1u-reverse),float(reverse)));
    origin=a.xyz/a.w;
    float3 ray=b.w==0?b.xyz:b.xyz/b.w-origin;
#if TI_INLINE_PRIMARY
    far_t=b.w==0?3.402823e38f:ti_camera_length(ray);
#else
    far_t=b.w==0?3.402823466e38f:length(ray);
#endif
    return ray;
}
#if TI_INLINE_PRIMARY
#if !TI_LOCAL_RESUME
bool ti_primary_id(uint2 p,float3 origin,float3 ray,float far_t,out TiHit hit){
    hit=(TiHit)0;
    float len=ti_camera_length(ray);
    if(len>0 && isfinite(len) && all(isfinite(origin)) && TI_RAW(0).z!=0u)
        return ti_raster_hit(p,origin,ray/len,far_t,hit);
    return false;
}
#endif
#else
bool ti_receiver(uint2 p,out TiHit hit,out bool valid){
    hit=(TiHit)0;
    valid=true;
    uint2 row=uint2(0,settings.region.y);
    float4 pos=TI_LOAD(primary_hits,p+TI_POSITION_PLANE*row);
    if(pos.w<=0)return false;
    float4 normal=TI_LOAD(primary_hits,p),face_id=TI_LOAD(primary_hits,p+row);
    // Validate engine-provided raster indices before using them to
    // address the unbounded geometry descriptor array.
    if(!all(isfinite(pos))||!all(isfinite(normal))||!all(isfinite(face_id))||
       normal.w<0 || abs(dot(normal.xyz,normal.xyz)-1)>0.002f ||
       any(face_id.xy<0)||any(face_id.xy!=floor(face_id.xy))||
       any(face_id.zw<0)||face_id.z+face_id.w>1.00001f||
       face_id.x>=ti_table(objects,0u).x){valid=false;return false;}
    if(face_id.y>=ti_table(objects,1u+uint(face_id.x)*5u).y){valid=false;return false;}
    hit.position=pos.xyz;hit.t=normal.w;hit.normal=normal.xyz;
    hit.obj=uint(face_id.x);hit.prim=uint(face_id.y);hit.uv=face_id.zw;
    return true;
}
#endif

#if TI_HYBRID_FILM
// Sample zero owns the raster hit. Remaining rays must be allowed to
// see even triangles which cover no pixel center anywhere in the image.
float2 ti_film_offset(uint2 p,uint domain,uint index){
    if(index==0u)return 0.5f;
    float2 shift=asfloat(TI_RAW(TI_RAW(22).w).xy);
#if !TI_SIGNALS
    // Rotated 2x and 4x patterns. The first location is set in rays.rs.
    if(settings.features.z==2u)return shift+0.75f;
    if(settings.features.z==4u && index<4u){
        float2 uv=index==1u?float2(7,3):(index==2u?float2(1,5):float2(5,7));
        return shift+uv*0.125f;
    }
#endif
    return shift+ti_path_sample(p,domain,0u,index);
}
#endif

#if TI_COVERAGE
// Never invent an SDK guide by averaging unrelated depths or normals.
// Allow a shared, coplanar surface to span a tessellation boundary.
bool ti_same_surface(uint2 p,TiHit hit){
    uint2 row=uint2(0,settings.region.y);
    float4 pos=TI_LOAD(primary_hits,p+TI_POSITION_PLANE*row);
    if(pos.w<=0)return false;
    float4 ids=TI_LOAD(primary_hits,p+row);
    if(uint(ids.x)!=hit.obj)return false;
    if(uint(ids.y)==hit.prim)return true;
    float4 plane=TI_LOAD(primary_hits,p);
    return dot(plane.xyz,hit.normal)>0.9999f &&
        abs(dot(hit.position-pos.xyz,plane.xyz))<=1e-5f*max(plane.w,1e-6f);
}
#endif

#if TI_DAYLIGHT
// A sheet uses the unused directional-light coordinates to mix the sky
// CDF into its one continuation. Sample the full BSDF on the other branch
// and divide by the same mixture on a miss or a hit. No extra ray.
static const float ti_sheet_sky_mass=0.25f;
void ti_sheet_scatter(inout TiScatter x,TiLobes l,float3 view,float3 normal,float2 u){
    const float sky=ti_sheet_sky_mass;
    if(u.y<sky){
        float3 incoming;
        float pdf;
        ti_sky_sample(float2(u.x,u.y/sky),x.dir,incoming,pdf);
        x.through=uint(dot(normal,x.dir)<0);
        x.spread=1;
        x.delta=0;
        x.pdf=(1-sky)*ti_bsdf_pdf(l,view,x.dir,normal)+sky*pdf;
    }else if(x.pdf>0){
        x.pdf=(1-sky)*x.pdf+(x.delta!=0u?0:sky*ti_sky_density(x.dir));
    }
}
#endif

// Both inline misses and misses at the Local queue cut use exactly the
// same competing sky density and throughput multiplication order.
float3 ti_sky_miss(float3 beta,float3 dir,bool atom,float pdf,float3 receiver,float3 n,float sky_mass){
    if(atom || sky_mass<0)return beta*ti_environment(dir);
#if TI_PROJECTED_SKY && TI_KEEP_AXIS
    // Reuse the precise probability from the originating surface. A new
    // tree walk would use different weights and break complementary MIS.
    float mass=sky_mass;
#else
    float mass=sky_mass>0?sky_mass:ti_source_mass(settings.region.z-1u,receiver,n);
#endif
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

// Finish the camera guides before carrying any loop state through the
// reflection query. On DXIL this shortens the lifetime of the path state.
// Only a base-color map is possible here, so the visibility test needs
// the interpolated normal and sheet weight, but no texture lookup.
#if TI_FUSED_LOCAL && TI_KEEP_AXIS && TI_EARLY_RR_GUIDES && !defined(__spirv__) && !TI_DECODED_AXIS
#define TI_EARLY_CONNECTION 1
#endif

void ti_primary_guides(uint2 p,uint index,TiHit hit,float3 view,float4 m[16],TiLobes l,
                       TiMedia media,TiInterface boundary,inout TiSignals signals){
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
#if TI_SIGNALS
    // The stochastic continuation can be diffuse even when a
    // glossy dielectric has a visible reflection. Follow its
    // virtual target once, independently of the sampled path.
#if TI_OPTICAL
    bool reflective=m[1].x>0 || m[8].z>0 ||
        (l.eta!=1 && any(m[4].rgb*m[4].w>0));
    if(index==0u && signals.roughness<0.3f && reflective){
        ti_secondary(p,hit,l,view,m[8].z>0.5f && m[1].x<0.5f,media,boundary,signals);
    }
#else
    if(index==0u && signals.roughness<0.3f && max(m[1].x,m[8].z)>0.5f){
        bool through=m[8].z>0.5f && m[1].x<0.5f;
        float3 dir=l.thin!=0u?-view:refract(-view,l.n,l.eta);
        through=through && dot(dir,dir)>0 && dot(dir,hit.normal)<0;
        if(!through)dir=reflect(-view,l.n);
        TiHit guide;
        float3 from=ti_depart(hit,through,m[8].w>0);
        signals.specular_distance=ti_closest_from(from,dir,0,65504,255u,face,guide)?min(guide.t,65504.0f):65504.0f;
#if !TI_FILTER_OUTPUT
        signals.motion=TI_LOAD(primary_hits,p+uint2(0,2u*settings.region.y)).xy;
#endif
    }
#endif
#endif
    signals.f0=lerp(r*r*saturate(m[4].rgb*m[4].w),saturate(m[0].rgb),saturate(m[1].x));
#if TI_RR_OUTPUT && TI_FILTERED_PATH && TI_ROUGH_BASE
    signals.f0=ti_rr_reflectance(signals.f0,signals.roughness,dot(view,signals.normal));
#endif
#if TI_EARLY_RR_GUIDES
    ti_filter_primary(p,signals);
#endif
}

float3 ti_reference(uint2 p,uint index,out bool valid,out TiSignals signals,out bool pending
#if TI_LOCAL_RESUME
    ,uint local_address
#endif
#if TI_CLUSTERED
    ,uint2 cluster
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
    bool hybrid=TI_RAW(4).x!=0u;
    TiMedia media=ti_media(asfloat(TI_RAW(1).x));
    float3 radiance=0,beta=1,origin,view,primary=0,fraction=0;
    TiHit hit;
    TiFootprint frame=(TiFootprint)0;
    float2 cone=0;
    float prev_pdf=1,sky_mass=0;
    float3 receiver=0,receiver_n=0;
    bool atom=true,found=true;
#if TI_ROULETTE || TI_LOCAL || TI_WAVEFRONT
    bool refracted=false;
#endif
#if TI_VCM
    float reserved=0;
    bool prior_connectable=false;
#endif
    uint start=0;
#if TI_LOCAL_RESUME
    start=TI_LOCAL_SPLIT+1u;
    ti_local_load(local_address,hit,view,beta,radiance,cone,atom,refracted,receiver,receiver_n,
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
        ti_resume(id,hit,found,origin,view,beta,radiance,prev_pdf,atom,refracted,media,receiver,receiver_n,
            cone,frame,signals,primary,fraction);
    }else
#endif
    {
#if TI_GUIDING
        if(index==0u)guide_out[p]=0;
#endif
#if TI_OPTICAL && !TI_RR_OUTPUT
        if(index==0u){
            secondary_out[p]=float4(1e8f,1e8f,1e8f,1e8f);
            secondary_out[p+uint2(0,settings.region.y)]=0;
        }
#endif
#if TI_HYBRID_FILM
        // Caustic branches share a film sample. Only sample zero can
        // reuse the matching primary visibility.
        uint sample_id=index&0x3fffffffu;
        float2 u=ti_film_offset(p,config.w,sample_id);
        bool raster_sample=sample_id==0u;
#else
        float2 u=!TI_DEFERRED && !hybrid && !TI_SIGNALS?ti_path_sample(p,config.w,0,index):float2(0.5f,0.5f);
        bool raster_sample=TI_DEFERRED || hybrid;
#endif
        float far_t;
        float3 ray=ti_camera_ray(float2(p)+u,origin,far_t);
        view=-normalize(ray);
#if TI_TRACE_CAMERA
        // This variant has no medium, mesh emitter or ray differential.
        // Keep indices and barycentrics until the material fetch can resolve
        // both geometry and shading attributes from the same triangle.
        bool covered=ti_trace_from(origin,-view,0,far_t,config.z,uint2(~0u,~0u),~0u,hit);
#if TI_FILTER_OUTPUT
        TiHit screen=hit;
        bool visible=covered;
        float3 direction=-view,camera_origin=origin;
        // In the fused RR pass the guide belongs to the exact primary
        // sample being shaded. A second projection can pick a different
        // triangle on a silhouette and would require a second traversal.
#if !defined(__spirv__) && !TI_FUSED_RR_CAMERA
        // Match the unfused visibility kernel's projection and division.
        // Even a last-bit difference can change the triangle at a silhouette.
        float camera_far=far_t;
#if TI_DISTANT_PATH
        direction=ti_filter_camera(float2(p)+u,camera_origin,camera_far);
#else
        direction=ray/length(ray);
#endif
        if(any(direction!=-view) || any(camera_origin!=origin) || camera_far!=far_t)
            visible=ti_trace_from(camera_origin,direction,0,camera_far,config.z,uint2(~0u,~0u),~0u,screen);
#endif
        signals.screen=float3(1e8f,1e8f,65504);
        if(visible){
            // Depth belongs to the camera ray. The shading point is later
            // anchored on the triangle for spawning secondary rays.
            screen.position=camera_origin+direction*screen.t;
#if TI_PT_TEMPORAL
            float2 mv=ti_surface_motion(p,screen,signals.pt.prior_position);
#else
            float2 mv=ti_motion(p,screen);
#endif
            signals.screen=float3(mv,ti_filter_z(asfloat(TI_RAW(25)),float4(screen.position,1)));
        }
#endif
        if(!covered){
            signals.emission=ti_environment(-view);
#if TI_EARLY_RR_GUIDES
            ti_filter_primary(p,signals);
#endif
            return signals.emission;
        }
#else
        if(raster_sample){
#if TI_INLINE_PRIMARY
            bool covered=ti_primary_id(p,origin,ray,far_t,hit);
#if TI_FILTER_OUTPUT
            signals.screen=float3(1e8f,1e8f,65504);
            if(covered)signals.screen=float3(ti_motion(p,hit),ti_filter_z(asfloat(TI_RAW(25)),float4(hit.position,1)));
#endif
            if(!covered){
#else
            if(!ti_receiver(p,hit,valid)){
                if(!valid)return 0;
#endif
                signals.emission=ti_environment(-view);
                return signals.emission;
            }
        }else if(!ti_closest(origin,-view,0,far_t,config.z,hit)){
#if TI_COVERAGE
            signals.other_surface=true;
#endif
            signals.emission=ti_environment(-view);return signals.emission;
        }
#if TI_COVERAGE
        else signals.other_surface=!ti_same_surface(p,hit);
#endif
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
#if TI_EARLY_CONNECTION
    {
        // Keep the hit from the camera query unchanged for the main loop.
        // Recompute the first surface there instead of keeping its entire
        // material live across the optical flow queries.
        TiHit first=hit;
        float4 m[16],uv;
        float3 dn[2],departure;
        if(!ti_path_material(first,view,cone.x,frame,dn,m,uv,departure,true)){
            ti_filter_primary(p,signals);
            valid=false;
            return 0;
        }
        m[8].w=0;
        TiInterface boundary=ti_boundary(media,first.obj,false,max(1.0f,m[3].z),false);
        TiLobes l=ti_material_lobes(m,first.normal,view,boundary);
        ti_primary_guides(p,index,first,view,m,l,media,boundary,signals);
    }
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
                float3 sky_light=ti_sky_miss(beta,-view,atom,prev_pdf,receiver,receiver_n,sky_mass);
                radiance+=sky_light;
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
        sky_mass=0;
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
#if TI_VCM
            // Surface connections never replace a phase-function vertex.
            reserved=0;prior_connectable=false;
#endif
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
#if !TI_DISTANT_PATH
            bool registered;
            float3 le=ti_mesh_emission(hit,-view,prev_pdf,atom,receiver,receiver_n,registered);
            radiance+=emission_weight*beta*le;
#endif
            float4 m[16],uv;
#if TI_EARLY_CONNECTION
            float4 attr[9];
            uint row=objects.Load(88+80*hit.obj);
            ti_attributes(hit,true,view,cone.x,frame,dn,departure,attr);
            TiConnection c=(TiConnection)0;
            if(settings.region.z!=0u){
                // ti_proposal_axis reads the true transmission from the
                // palette. Defer rejection of back faces to ti_lit_side.
                c=ti_propose(hit,false,true,p,bounce,index,false);
#if TI_PROJECTED_SKY && TI_KEEP_AXIS
                sky_mass=c.sky_mass;
#endif
                receiver_n=c.two_sided?0:hit.normal;
                if(c.weight>0){
                    float3 ns=ti_shading_normal(attr[0].xyz,hit.normal,view);
                    if(ti_lit_side(hit.normal,ns,c.ray.direction,read_image(0,int2(10,row)).w))
                        c.weight*=ti_light_visibility(hit.position,face,c.ray,departure);
                    else c.weight=0;
                }
            }
            [unroll]for(uint j=0;j<16;j++)m[j]=0;
            ti_finish_material(hit,row,attr,m,uv);
#else
            // Keep raster positions, including edge fallbacks. A camera
            // query in this pass still needs the same anchor as later hits.
            if(!ti_path_material(hit,view,cone.x,frame,dn,m,uv,departure,TI_TRACE_CAMERA||TI_LOCAL_RESUME||bounce>0u)){
#if TI_EARLY_RR_GUIDES
                if(bounce==0u)ti_filter_primary(p,signals);
#endif
                valid=false;
                break;
            }
#endif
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
                if(TI_FIRST_HIT(bounce))signals.emission+=beta*m[0].rgb;
                break;
            }
#endif
#if !TI_TERMINAL_VISIBILITY
            if(bounce>settings.features.y)break;
#endif
#if TI_SURFACE_ONLY
            m[8].w=0;
#endif
            TiInterface boundary=ti_surface_boundary(media,hit.obj,m[14].z>0,max(1.0f,m[3].z),m[8].w>0,m[1].w);
#if TI_RESTIR_PT
            pt_surface=pt_surface && media.depth==0u && boundary.op==0u;
#endif
            l=ti_material_lobes(m,hit.normal,view,boundary);
#if TI_FRAME_CACHE
            // Leave the camera response, glossy highlights, transmission
            // and medium boundaries on the independent path. A miss keeps
            // the original ray, sample addresses and entire bounce budget.
            float alpha2=l.alpha.x*l.alpha.y;
            if(bounce==0u)seed.specular=m[1].x>0.5f || alpha2<0.0016f || m[8].z>0 || m[8].w>0;
#if !TI_CACHE_QUEUE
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
#endif
#if !TI_DEFERRED && !TI_STANDALONE && !TI_FILM_SINGLE
            // Fused Hybrid requires one caustic pass. Other integrators
            // can branch on an indirect glossy interface.
            // Decide before drawing any outgoing direction or emitter here.
            // Never condition the branching factor on an observed bright hit.
            if(bounce==1u && TI_RAW(5).w!=0u && any(fraction>0) &&
                max(m[1].x,m[8].z)>0 && max(l.alpha.x,l.alpha.y)<0.25f)
                signals.split=true;
#endif
            float3 matte;
#if !TI_EARLY_CONNECTION
            if(TI_FIRST_HIT(bounce))ti_primary_guides(p,index,hit,view,m,l,media,boundary,signals);
#endif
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
            float local_weight=1.0f;
#if !TI_EARLY_CONNECTION
            TiConnection c=(TiConnection)0;
#if TI_RESTIR_PT
            float nee_pdf=0;
#endif
#if TI_DEFERRED || TI_INLINE_PATH
            bool transmit=l.glass>0||m[10].w>0;
#if TI_DECODED_AXIS
            // The resumed hit gets its normal in ti_path_material. Use that
            // same normal for the light draw and complementary sky MIS.
            receiver_axis=(TI_RAW(17).x!=0u && transmit)?0:hit.normal;
#endif
            bool exact=false;
#if TI_PUNCTUAL
            if(TI_FIRST_HIT(bounce) && media.depth==0u && m[8].w<=0){
                uint2 mask=TI_RAW(23).xy;
#if TI_CLUSTERED
                // Backfacing lights may illuminate a transmissive receiver.
                if(!transmit){
#if TI_HYBRID_FILM
                    mask=index==0u?cluster:ti_film_lights(mask,hit);
#else
                    mask=cluster;
#endif
                }
#endif
                // Backlighting can arrive from either side of a thin sheet.
                // With mixed emitters keep the two-sided tree proposal on
                // these receivers. Opaque surfaces still sum punctual lights.
                exact=countbits(mask.x)+countbits(mask.y)<=8u
                    && (m[10].w<=0 || TI_RAW(23).z==settings.region.z);
                if(exact){
#if TI_HYBRID_FILM
                    {
                        float scale=1;
#else
                    if(index==0u){
                        float scale=float(settings.features.z);
#endif
                        float3 direct_diffuse;
                        radiance+=scale*ti_punctual(mask,hit,view,l,m,transmit,direct_diffuse);
                        signals.diffuse+=scale*direct_diffuse;
                    }
                    if(TI_RAW(23).z==settings.region.z)local_weight=0;
                }
            }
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
#if TI_DEFERRED || TI_INLINE_PATH
                {
                    bool daylight=false;
#if TI_DAYLIGHT
                    daylight=bounce==0u && signals.roughness>=0.3f && any(signals.albedo>0);
#endif
                    c=ti_propose(hit,false,transmit,p,bounce,index,exact,daylight);
                    sky_mass=c.sky_mass;
                }
#elif TI_DISTANT_PATH && TI_STANDARD && TI_SURFACE_ONLY
                // Keep the draw, density and MIS intact. Only visibility
                // for an identically zero response can be discarded.
                c=ti_propose(hit,false,l.glass>0||m[10].w>0,p,bounce,index,false);
#if TI_PROJECTED_SKY && TI_KEEP_AXIS
                sky_mass=c.sky_mass;
#endif
#if TI_KEEP_AXIS
                receiver_n=c.two_sided?0:hit.normal;
#endif
                if(c.weight>0){
                    if(ti_lit_side(hit.normal,l.n,c.ray.direction,m[10].w))
                        c.weight*=ti_light_visibility(hit.position,face,c.ray,departure);
                    else c.weight=0;
                }
#else
                c=ti_connect(hit,false,l.glass>0||m[10].w>0,p,bounce,index,departure);
#endif
            }
#endif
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
                float density=ti_bsdf_pdf(l,view,d,hit.normal);
#if TI_GUIDING || TI_PHOTONS
                density=ti_guided_pdf(proposal,alternate,d,density);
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
#if TI_DEFERRED || TI_INLINE_PATH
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
                radiance+=contribution;
#if TI_DAYLIGHT
                // This rough sheet has no tracked optical target. Its ID
                // slot (positive for real receivers, zero for no target)
                // can carry the exact first-hit sunlight to the RR pass.
                if(sky_mass<0){
#if TI_RR_OUTPUT
                    signals.optical_target=float4(-1,contribution);
#else
                    secondary_out[p+uint2(0,settings.region.y)]=float4(-1,contribution);
#endif
                }
#endif
#endif
                if(TI_FIRST_HIT(bounce))signals.diffuse+=beta*li*matte;
#if TI_RESTIR_PT && !TI_DEFER_VISIBILITY
                // The resolved sun has a separate RR guide. Resample the
                // stochastic continuation, never this deterministic term.
                if(pt_surface && sky_mass>=0){
                    TiPtLink join=ti_pt_link(link,signals.pt.surface,hit,incoming,nee_pdf,anchor_plane,view,bounce);
                    ti_pt_offer(signals.pt,p,2u*bounce,contribution,bounce==0u?beta*li*matte:contribution*fraction,survival,ti_pt_light(join,c));
                }
#endif
            }
#if TI_SPATIAL
            if(TI_FIRST_HIT(bounce)){
                primary=radiance;
                signals.glass=l.glass;
            }
#endif
            float2 choices=ti_path_sample(p,domains.x,bounce,index);
            // Four-way fanout stratifies the Fresnel decision with a common
            // random rotation. Correlate no other suffix dimensions.
            if(signals.split && bounce==1u && TI_RAW(5).w==3u)
                choices.y=frac(ti_path_sample(p,domains.x,bounce,index&0x3fffffffu).y+0.25f*float(index>>30u));
#if TI_GUIDING || TI_PHOTONS
            x=ti_guided_sample(proposal,alternate,l,hit.normal,view,pair_u,choices);
            if(TI_FIRST_HIT(bounce))signals.proposal=x.dir;
#else
#if TI_ROUGH_BASE && (TI_FUSED_RR_CAMERA || ((!defined(__spirv__) || TI_FUSED_LOCAL) && TI_LOCAL_CONE && TI_SINGLE_CUTOUT))
            x=ti_sample_bsdf(l,hit.normal,view,pair_u,choices,true);
#else
            x=ti_sample_bsdf(l,hit.normal,view,pair_u,choices);
#endif
#endif
#if TI_DAYLIGHT
            if(sky_mass<0)
                ti_sheet_scatter(x,l,view,hit.normal,ti_path_sample(p,settings.layout_info.y,0,index));
#endif
#if TI_DEFER_VISIBILITY
            // Evaluate both responses before tracing visibility so the
            // material does not stay live across traversal. A rejected
            // continuation still contributes its direct illumination.
            float3 f=0;
            if(x.pdf>0)f=ti_response(m,l,hit.normal,view,x.dir,x.delta!=0u,matte);
#if TI_EARLY_ORIGIN
            // Release the incident direction and contact geometry before
            // tracing the shadow. Only reflection consumes membership,
            // so crossing a transmitted boundary below cannot change it.
            origin=ti_scatter_origin(hit,x.through!=0u,m[8].w>0,view,bounce>0u && media.depth>0u);
#endif
            if(any(nee>0))nee*=ti_light_visibility(hit.position,face,c.ray,departure);
            radiance+=nee;
#if TI_RESTIR_PT
            if(pt_surface && sky_mass>=0){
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
#if TI_SPATIAL
                signals.transmitted=x.through!=0u;
#endif
                fraction=saturate(matte/max(1e-30f,f));
                primary=radiance;
            }
#if TI_RESTIR_PT
            if(pt_surface){
                link=ti_pt_link(link,signals.pt.surface,hit,incoming,x.delta==0u?x.pdf:-1,anchor_plane,view,bounce);
                incoming=ti_pt_edge(hit.normal,l,x);
            }
#endif
            beta*=f/x.pdf;
            if(x.through!=0u && !ti_cross(media,boundary,hit.obj)){valid=false;break;}
#if !TI_EARLY_ORIGIN
            origin=ti_scatter_origin(hit,x.through!=0u,m[8].w>0,view,bounce>0u && media.depth>0u);
#endif
            eta=x.through!=0u && l.thin==0u?l.eta:1;
        }
        if(!any(beta>0))break;
#if TI_ROULETTE
        // Continuations from shaded indirect vertices get one independent
        // draw per outgoing segment, before observing its next hit.
        // Do not repeatedly play roulette through a refractive stack.
        // A weak path behind a window can dominate a small visible detail.
        refracted=refracted || (x.through!=0u && l.glass>0);
        if(bounce>=1u && !refracted){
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
        if(!volume && media.depth>0u)enclosing=media.ids[media.depth-1u];
#endif
#if TI_TERMINAL_VISIBILITY
        // Continue to apply closest-ray alpha cutoffs and self-hit rejection.
        // A miss still needs the original sky and MIS evaluation.
        bool terminal=bounce==settings.features.y;
        bool visibility_only=terminal;
#if TI_ROULETTE && TI_FUSED_RR_CAMERA
        // This draw applies only to a non-emitting first hit. A miss
        // still receives the full sky contribution with the original MIS.
        bool first_receiver=bounce==0u && x.delta==0u && TI_RAW(4).y!=0u;
        float survive=first_receiver?ti_first_receiver(p,index,beta):1.f;
        // Both RR distances are weighted by the corresponding radiance.
        // With no direct light and no surviving suffix the weights are zero,
        // so any valid blocker suffices. Keep the full endpoint tests.
        visibility_only=visibility_only || (survive==0 && !any(radiance!=0) && !any(signals.diffuse!=0));
#endif
        found=ti_trace_from(origin,x.dir,0,3.402823466e38f,255u,face,enclosing,target,departure,visibility_only);
        if(found && terminal){
            signals.segments=float(bounce+2u);
            break;
        }
#else
        found=ti_trace_from(origin,x.dir,0,3.402823466e38f,255u,face,enclosing,target,departure);
#endif
#if TI_ROULETTE && TI_FILTERED_PATH && TI_SURFACE_ONLY && !TI_LOCAL && !TI_FRAME_CACHE
#if TI_FUSED_RR_CAMERA
        if(found && first_receiver){
#else
        if(bounce==0u && found && x.delta==0u && TI_RAW(4).y!=0u){
            float survive=ti_first_receiver(p,index,beta);
#endif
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
#if TI_KEEP_AXIS
                    hit.position,receiver_n,sky_mass);
#else
                    hit.position,ti_proposal_axis(hit,false),sky_mass);
#endif
                radiance+=sky_light;
#if TI_RESTIR_PT
                if(pt_surface)ti_pt_offer(signals.pt,p,2u*bounce+1u,sky_light,sky_light*fraction,
                                          survival,ti_pt_escape(link,x.dir,x.pdf,x.delta!=0u));
#endif
            }
            break;
        }
#else
        receiver=hit.position;
#if TI_DECODED_AXIS && (TI_DEFERRED || TI_INLINE_PATH)
        receiver_n=receiver_axis;
#elif !TI_KEEP_AXIS
        receiver_n=ti_proposal_axis(hit,volume);
#endif
#endif
        hit=target;
        view=-x.dir;
        prev_pdf=x.pdf;
        atom=x.delta!=0u;
#if TI_LOCAL && !TI_LOCAL_RESUME
        // Misses finish here, including free-flight events in a medium.
#if TI_PRIMARY_QUEUE
        signals.distance=found?min(65504.0f,hit.t):65504.0f;
#if TI_CACHE_QUEUE
        if(found && !seed.specular && !atom && media.depth==0u && all(beta>1e-5f)){
            float3 suffix;
            if(ti_frame_resolve(hit,view,media,suffix)){
                radiance+=beta*suffix;
                break;
            }
        }
#endif
#endif
        if(bounce==TI_LOCAL_SPLIT && found && !keep_inline){
            ti_local_save(p,hit,view,beta,radiance,cone,atom,refracted,receiver,receiver_n,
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
        ti_suspend(id,hit,found,origin,view,beta,radiance,prev_pdf,atom,refracted,media,receiver,receiver_n,
            cone,frame,signals,primary,fraction);
        pending=true;
        return 0;
        }
#endif
#if TI_PRIMARY_QUEUE && !TI_LOCAL_RESUME
        // At this cut every surviving hit was queued. Resolve the sky
        // miss using the same MIS weight as the next loop iteration.
        if(config.x!=0u)radiance+=ti_sky_miss(beta,-view,atom,prev_pdf,receiver,receiver_n,sky_mass);
    }while(false);
#else
    }
#endif
#if TI_SPATIAL
    // Unlit, volume-only and invalid primary events have no surface guide.
    if(any(signals.normal)){
        float3 indirect=max(0,radiance-primary);
        signals.gi=fraction*indirect;
        float3 glossy=indirect-signals.gi;
        if(signals.transmitted)signals.transmission=glossy;
        else signals.reflection=glossy;
        radiance=primary;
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
