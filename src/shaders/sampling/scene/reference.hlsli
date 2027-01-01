// Local and the single-volume integrator can release material data
// before traversal without extending a full nested-medium stack's lifetime.
#if TI_RAW_SINGLE_DISPATCH && TI_STANDARD && TI_NO_MAPS && defined(TI_OPAQUE_SCENE) && !TI_THIN_DIRECT && !TI_PIXEL_PROBE && !TI_LAYERS && !TI_RTXPT && !TI_POINT_PROGRAM
// Opaque visibility is binary, so the shaded contribution can wait for it
// while the continuation consumes the remaining material response.
#define TI_DEFER_RAW_SHADOW 1
#endif
#define TI_DEFER_VISIBILITY (TI_GUIDE_SUFFIX || TI_REUSE_GUIDES || (TI_SHARC && TI_FRAME_SEED) || TI_DEFER_RAW_SHADOW)
#if TI_SEALED_RECEIVER_FACES && TI_DEFER_RAW_SHADOW && TI_TRANSLATION_ONLY_GEOMETRY && !defined(TI_NEE_EXCLUSIONS) && !TI_SMOOTH_DIRECT && !TI_SURFACE_OFFSET && !HY_REAR_TRANSMISSION
#define TI_SEALED_RECEIVER_ACTIVE 1
bool ti_sealed_receiver(TiHit hit){
    const uint2 receiver=TI_RAW(22).zw;
    if(hit.obj!=receiver.x || hit.prim>=12u || settings.layout_info.z==0u)return false;
    [unroll]for(uint face=0;face<TI_SEALED_RECEIVER_FACES;++face){
        const uint4 low=TI_RAW(receiver.y+2u*face);
        if((low.w & (1u<<hit.prim))!=0u && all(hit.position>=asfloat(low.xyz))
           && all(hit.position<=asfloat(TI_RAW(receiver.y+1u+2u*face).xyz)))return true;
    }
    return false;
}
#endif
// Evaluate both directions of the same surface with one response loop.
// On SPIR-V this helps the fixed-level dielectric path in the first
// dispatch. The continuation retains its existing evaluation order.
#if TI_REUSE_GUIDES && TI_SIMPLE_LOBES && !TI_LOCAL_RESUME && (!defined(__spirv__) || TI_ATLAS_DIELECTRIC)
#define TI_PAIRED_RESPONSE 1
#endif
#ifndef TI_INLINE_PATH
#define TI_INLINE_PATH 0
#endif
// A single binary cutout makes coverage zero or one. In dense cutouts
// most light connections can be blocked. Test
// visibility before evaluating the direct BSDF and MIS in these kernels.
#if TI_SINGLE_CUTOUT && TI_LOCAL_CONE && TI_ROUGH_BASE && !TI_DEFER_VISIBILITY && !TI_THIN_DIRECT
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

#if TI_SPARSE_LIGHTING
// Each 2x2 quad receives a fresh permutation every four frames. Exchanging
// diagonals first gives half rate exactly one path per horizontal pair and
// visits every pixel in two frames. No lighting history is read here.
uint ti_lighting_phase(uint2 quad){
    uint frame=settings.region.w;
    uint key=ti_pcg(quad.x^ti_pcg(quad.y^ti_pcg(frame>>2u)));
    return (key^frame)&3u;
}
bool ti_has_lighting(uint2 p){
    uint corner=((p.x&1u)+2u*(p.y&1u))^ti_lighting_phase(p>>1u);
    return (corner^((corner&1u)<<1u))<TI_RAW(17).w;
}
#if TI_REUSE_GUIDES && !TI_LOCAL_RESUME
// The dense camera pass has completed inactive pixels. Enumerate only
// the selected ranks of a Local tile, in the same order as its consumer.
// The padded right and bottom edges are clipped after the permutation.
bool ti_lighting_tile(inout uint2 p,uint lane){
    uint2 group=(p%TI_LOCAL_SIDE)/8u;
    uint n=(group.y*(TI_LOCAL_SIDE/8u)+group.x)*64u+lane;
    const uint side=TI_LOCAL_SIDE/2u;
    uint r=n/(side*side);
    if(r>=TI_RAW(17).w)return false;
    uint2 quad=p/TI_LOCAL_SIDE*side+uint2(n%side,n/side%side);
    uint corner=(r^((r&1u)<<1u))^ti_lighting_phase(quad);
    p=2u*quad+uint2(corner&1u,corner>>1u);
    return true;
}
#else
uint2 ti_lighting_pixel(uint2 p){
    // Keep the original 8x8 footprint, including the padded lanes at edges.
    // Group equal ranks into contiguous lanes before shading. No warp crosses
    // a Local queue tile boundary or needs a new work list.
    uint lane=(p.x&7u)+8u*(p.y&7u);
    uint2 quad=(p>>1u)&~3u;
    quad+=uint2(lane&3u,(lane>>2u)&3u);
    uint r=lane>>4u;
    uint corner=(r^((r&1u)<<1u))^ti_lighting_phase(quad);
    return 2u*quad+uint2(corner&1u,corner>>1u);
}
#endif
bool ti_begin_lighting(uint2 p,inout float3 radiance,inout float gain){
#if !TI_REUSE_GUIDES
    if(!ti_has_lighting(p))return false;
#endif
    uint quarters=TI_RAW(17).w;
    // Camera emission is dense. Only the remaining stochastic contribution
    // needs inverse probability compensation. Keep throughput, the light
    // feedback and roulette probabilities identical to full-rate tracing.
    radiance*=0.25f*float(quarters);
    gain=4.0f/float(quarters);
    return true;
}
#endif

float3 ti_camera_ray(float2 pixel,out float3 origin,out float far_t){
    uint reverse=TI_RAW(0).y;
    float2 clip=(pixel/ti_camera_extent()-0.5f)*float2(2,-2);
    float4 a=ti_unproject(float4(clip,float(reverse),float(1u-reverse)));
    float4 b=ti_unproject(float4(clip,float(1u-reverse),float(reverse)));
    origin=a.xyz/a.w;
    float3 ray=b.w==0?b.xyz:b.xyz/b.w-origin;
    far_t=b.w==0?3.402823466e38f:length(ray);
    return ray;
}



#if TI_SKY_QUADS
uint ti_sky_patch(float3 dir){
    float2 uv=ti_env_square(ti_sky_rotate(dir,-settings.sky_rotation.xyz));
    uint2 xy=min(TI_ENV_SIDE-1u,uint2(uv*float(TI_ENV_SIDE)));
    uint base=settings.region.z-TI_ENV_COUNT;
    uint4 first=uint4(TI_LOAD(emitters,ti_emitter_at(base+(xy.y>>8u),4)));
    uint key=first[xy.x>>8u];
    for(uint bit=128u;key>=TI_ENV_COUNT && bit!=0u;bit>>=1u){
        uint4 links=uint4(TI_LOAD(emitters,ti_emitter_at(base+(key-TI_ENV_COUNT),4)));
        uint2 pair=(xy.y&bit)?links.zw:links.xy;
        key=(xy.x&bit)?pair.y:pair.x;
    }
    return base+key;
}
#endif
// A continuation sees the original HDRI. Both MIS and the feedback
// record need the same emitter that could have proposed this direction.
float3 ti_sky_miss(float3 beta,float3 dir,bool atom,float pdf,float3 receiver,float3 n,uint2 pixel,uint event){
    if(atom)return beta*ti_environment(dir);
#if TI_SKY_QUADS
    uint key=ti_sky_patch(dir);
    float density=TI_LOAD(emitters,ti_emitter_at(key,1)).w;
#else
    uint key=settings.region.z-1u;
    float density=ti_sky_mixture(dir,n,ti_sky_density(dir),true);
#endif
    float mass=ti_source_mass(key,receiver,n);
    float3 value=beta*ti_environment(dir)*ti_power(pdf,mass*density);
#if TI_NEE_FEEDBACK && !(TI_SHARC && TI_FRAME_SEED)
    ti_at_offer(pixel,event,key,value);
#endif
    return value;
}

#if TI_ROULETTE
float ti_survival(float3 beta){
#if TI_TUNE_ROULETTE
    const float minimum=asfloat(TI_RAW(23).x);
#else
    const float minimum=0.125f;
#endif
    return clamp(asfloat(TI_RAW(17).z)*max(beta.x,max(beta.y,beta.z)),minimum,1.0f);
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
    signals.albedo=saturate(m[0].rgb)*(1-saturate(m[1].x))*(1-saturate(m[8].z));
    float r=(1-l.eta)/(1+l.eta);
#if TI_RTXPT
    float3 cameraEmission=signals.emission;
#if TI_PREPARE_GUIDES && !TI_SPARSE_LIGHTING
    // The following lighting dispatch already evaluates emitter visibility.
    // Leave that fetch out of the camera-only kernel.
    cameraEmission=0;
#endif
    if(index==0u)ti_rtxpt_guides(p,hit,view,m,l,media,boundary,dn,cameraEmission,signals.rr_branch);
    else ti_rr_add_emission(p,signals.emission);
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
                // The previous list supplies every stratum. Only the final
                // sample publishes a reservoir for the following frame.
#if TI_MULTI_GUIDES
                if(settings.options.w+1u==settings.features.z)
#endif
                {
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
    }
    float current=dot(asfloat(TI_RAW(11)),float4(h.position,1));
    nee_output.Store2(ti_at_pixel(p),uint2(h.obj+1u,asuint(current)));
    ti_at_start(tile,h.position);
}
#endif
#if TI_PREPARE_GUIDES
// The first lighting dispatch owns this RGBA32F slot after the guide pass.
// Use a negative normal float to tag a cached triangle and positive words
// for packed media. Zero x distinguishes sky (w=1) from an invalid path (w=0).
void ti_store_primary(uint2 p,TiHit hit,TiMedia media){
    if(media.depth==0u && hit.prim<0x7f000000u){
        // ti_at_begin already stored the instance. Keep the raw hit, including
        // the barycentrics used to re-anchor the surface in ti_closest.
        TI_STORE(p,float4(asfloat(0x80800000u+hit.prim),hit.t,hit.uv));
        return;
    }
    // Eight 15-bit instance IDs plus one, with zero as the empty entry.
    uint4 ids=0;
    [loop]for(uint i=0u;i<media.depth;i++)
        ids[i>>1u]|=(media.ids[i]+1u)<<(15u*(i&1u));
    TI_STORE(p,asfloat(ids+0x00800000u));
}
#elif TI_REUSE_GUIDES && !TI_LOCAL_RESUME
void ti_load_media(uint4 words,inout TiMedia media){
    uint4 ids=words-0x00800000u;
    [loop]for(uint i=0u;i<8u;i++){
        uint id=(ids[i>>1u]>>(15u*(i&1u)))&32767u;
        if(id==0u)break;
        uint obj=id-1u;
#if TI_HIT_QUEUE
        // The camera guide serializes the outermost medium first.
        ti_push_instance(media,obj);
#else
        media.ids[i]=obj;
        uint row=objects.Load(88u+80u*obj);
        media.indices[i]=max(1.0f,read_image(0,int2(3,row)).z);
        media.depth++;
#endif
    }
}
#endif
// Camera-only open surfaces fully replace all four guide planes. Only sky,
// a rejected sample or an unlit hit needs the default planes in this pass.
#define TI_LATE_SKY (TI_RTXPT && TI_PREPARE_GUIDES && TI_OPEN_ONLY)
#if TI_RTXPT
void ti_sky_guides(uint2 p,float3 view){
    // Sky motion is angular. Camera translation does not move the sky.
    uint2 row=uint2(0,settings.region.y);
    float2 angular=ti_rtxpt_project(p,float4(-view,0),0);
    secondary_out[p]=0;
    secondary_out[p+row]=0;
    secondary_out[p+2*row]=0;
    secondary_out[p+3*row]=float4(angular,0,0);
}
#endif
#if TI_HIT_DRIVEN
// Recover the same 8x8 group and rank as ti_local_pop, also after SER.
uint ti_hit_slot(){
    uint2 p=DispatchRaysIndex().xy;
    uint lane=(p.x&7u)+8u*(p.y&7u);
    p.y+=asuint(settings.gates.z);
    uint2 group=(p%TI_LOCAL_SIDE)/8u;
    uint rank=(group.y*(TI_LOCAL_SIDE/8u)+group.x)*64u+lane;
    return ti_local_slot(ti_local_tile(p),rank);
}
TiMedia ti_read_stack(uint address,uint count){
    TiMedia m=ti_media(asfloat(TI_RAW(1).x));
#if !TI_OPEN_HIT
    m.depth=count;
    [loop]for(uint j=0;j<count;j++)
        m.ids[j]=path_state.Load(address+j*4u);
#endif
    return m;
}
[shader("closesthit")]
void ti_closest_vertex(inout TiRayState path,in BuiltInTriangleIntersectionAttributes attr){
    uint slot=ti_hit_slot();
    uint addr=ti_side_address(slot);
    uint pixel=path_state.Load(slot);
    uint2 p=uint2(pixel%settings.region.x,pixel/settings.region.x);
    TiHit hit=(TiHit)0;
    hit.obj=InstanceID();
    hit.prim=PrimitiveIndex();
#if TI_POSE_GROUPS
    hit.obj+=GeometryIndex();
#elif TI_CLUSTERED_BLAS
    hit.prim+=GeometryIndex();
#endif
    hit.uv=attr.barycentrics;
    hit.t=RayTCurrent();
    float3 incoming=WorldRayDirection();
#if !TI_DEFER_HIT_PLANE
    ti_resolve_geometry(hit,incoming,true);
#endif
    uint flags=path.words[1].w;
    TiMedia media=ti_read_stack(addr,(flags>>8u)&15u);
#if TI_POINT_PROGRAM
    media.region=(flags>>16u)&255u;
#ifdef TI_POINT_REFLECTION
    media.image=flags&ti_image_mask;
#endif
#endif
    float3 view=-incoming;
    uint bounce=flags&255u;
#if TI_GUIDE_PAIR
    const uint index=1u;
#elif TI_MULTI_GUIDES
    uint index=settings.options.w;
#else
    const uint index=0u;
#endif
    uint3 domains=asuint(settings.gates.xyz);
    uint4 config=TI_RAW(0);
    bool valid=true,found=true;
    TiSignals signals=(TiSignals)0;
    float3 origin=0;
    float3 beta=asfloat(path.words[0].xyz);
    float3 radiance=asfloat(path.words[1].xyz);
    float prev_pdf=asfloat(path.words[0].w);
    float3 receiver=0,receiver_n=0,primary=0,fraction=0;
    bool atom=(flags&ti_delta)!=0;
    float2 cone;
    TiFootprint frame=(TiFootprint)0;
    cone=asfloat(path.words[4].xy);
    cone.x+=hit.t*cone.y;
#if !TI_OPEN_HIT
    if(atom){
        frame.dx=asfloat(path_state.Load3(addr+32u));
        frame.dy=asfloat(path_state.Load3(addr+44u));
        frame.vx=asfloat(path_state.Load3(addr+56u));
        frame.vy=asfloat(path_state.Load3(addr+68u));
#if !TI_DEFER_HIT_PLANE
        frame.dx=ti_on_plane(frame.dx+hit.t*frame.vx,-view,hit.normal);
        frame.dy=ti_on_plane(frame.dy+hit.t*frame.vy,-view,hit.normal);
#endif
    }
#endif
    signals.rr_branch=path.words[4].z;
    signals.rr_t=asfloat(path.words[4].w);
#if TI_STRATIFY_GLASS && !TI_ROUGH_BASE
    const bool cameraInAir=false;
#endif
    ti_at_list=path.words[2].w&~3u;
    ti_at_slots=path.words[2].w&3u;
    ti_at_length=asfloat(path.words[3].w);
    ti_at_seed=0;
    ti_at_scatter(hit.t,cone.x);
    // Match the feedback and guide encoding at the Local handover.
    if(bounce==TI_LOCAL_SPLIT+1u){
        ti_at_length=asfloat(asuint(ti_at_length)&~3u);
        if(index==0u){
            ti_rr_suspend(p,signals);
            ti_rr_resume(p,signals);
        }
    }
    do{
#else
float3 ti_reference(
    uint2 p,uint index,out bool valid,out TiSignals signals,out bool pending
#if TI_LOCAL_RESUME
    ,uint local_address
#endif
){
    pending=false;
#if TI_ORCA && !TI_LOCAL_RESUME
    bool specular_primary=false;
#endif
#if TI_ORCA && TI_FRAME_SEED
    TiFrameVertex seed=(TiFrameVertex)0;
#endif
#if TI_SHARC && TI_FRAME_SEED
    TiRcUpdate update=ti_rc_begin();
#endif
    signals=(TiSignals)0;
    valid=true;
    uint4 config=TI_RAW(0);
    TiMedia media=ti_media(asfloat(TI_RAW(1).x));
#if TI_POINT_PROGRAM
    media.region=ti_program_camera();
#endif
    float3 radiance=0,beta=1,origin,view,primary=0,fraction=0;
#if TI_SPARSE_LIGHTING
    // Only selected paths ever reach a continuation queue.
    float lighting_gain=TI_LOCAL_RESUME?4.0f/float(TI_RAW(17).w):1.0f;
#endif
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
#elif !TI_REUSE_GUIDES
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
    {
#if TI_GUIDING
        if(index==0u)guide_out[p]=0;
#endif
        // Sample zero stays at the guide location on filtered paths.
        uint film_index=index&0x3fffffffu;
#if TI_REUSE_GUIDES
        float2 u=0.5f;
#else
        float2 u=(!TI_SIGNALS && !TI_RTXPT)?ti_path_sample(p,config.w,0,index):float2(0.5f,0.5f);
#endif
        if(TI_RAW(4).x!=0u && film_index!=0u)u=ti_path_sample(p,config.w,0,film_index);
        float far_t;
        uint2 film_pixel=p;
#if TI_REFERENCE_WINDOW
        film_pixel+=TI_RAW(13).xy;
#endif
        float3 ray=ti_camera_ray(float2(film_pixel)+u,origin,far_t);
        view=-normalize(ray);
#if TI_RTXPT && !TI_REUSE_GUIDES && !TI_LATE_SKY
        if(index==0u)ti_sky_guides(p,view);
#endif
#if TI_INLINE_PATH
        // This variant has no medium, mesh emitter or ray differential.
        // Keep indices and barycentrics until the material fetch can resolve
        // both geometry and shading attributes from the same triangle.
        bool covered=ti_trace_from(origin,-view,0,far_t,config.z,uint2(~0u,~0u),~0u,hit,0,false,true);
        if(!covered){
            signals.emission=ti_camera_background(origin,-view);
            return signals.emission;
        }
#elif TI_REUSE_GUIDES
        float4 data=dst[p];
        if(data.x==0.0f){
            if(data.w==0.0f){valid=false;return 0;}
            signals.emission=ti_camera_background(origin,-view);return signals.emission;
        }
        // With no closed media, every nonzero slot holds a triangle.
        // Keep the SPIR-V branch to preserve its established rounding.
        // A 32-bit byte address limits 12-byte index triples to < 0x7f000000.
#if !TI_OPEN_HIT || defined(__spirv__)
        if(data.x<0)
#endif
        {
            hit.obj=nee_output.Load(ti_at_pixel(p))-1u;
            hit.prim=asuint(data.x)-0x80800000u;
            hit.t=data.y;hit.uv=data.zw;
            ti_resolve_geometry(hit,-view,true);
        }
#if !TI_OPEN_HIT || defined(__spirv__)
        else if(!ti_closest(origin,-view,0,far_t,config.z,hit)){valid=false;return 0;}
#endif
#else
        if(!ti_closest(origin,-view,0,far_t,config.z,hit)){
#if TI_PREPARE_GUIDES
            TI_STORE(p,float4(0,0,0,1));
#if TI_LATE_SKY
            if(index==0u)ti_sky_guides(p,view);
#endif
#endif
            signals.emission=ti_camera_background(origin,-view);return signals.emission;
        }
#endif
#if TI_REUSE_GUIDES
        ti_at_start(nee_output.Load(ti_at_pixel(p)+16u),hit.position);
#elif TI_NEE_FEEDBACK && !TI_INLINE_PATH
        ti_at_begin(p,hit);
#if TI_PREPARE_GUIDES
        // The Local pass consumes this offset before its first suspension.
        nee_output.Store(ti_at_pixel(p)+16u,ti_at_list);
#endif
#endif
#if (!TI_STANDARD || !TI_NO_MAPS) && !TI_LINEAR_REPEAT && !TI_LINEAR_MAPS
        // Unmapped and fixed level-zero materials never use the footprint.
        frame=ti_camera_frame(hit.position,view,hit.normal);
        cone=ti_camera_cone(hit.position);
#elif TI_SHARC
        cone=ti_camera_cone(hit.position);
#endif
#if TI_REUSE_GUIDES
#if !TI_OPEN_ONLY
        if(data.x>0)ti_load_media(asuint(data),media);
#endif
#else
#if !TI_SURFACE_ONLY && !TI_OPEN_ONLY
        if(TI_RAW(4).z!=0u && !ti_interior(media,hit.position,view,uint2(hit.obj,hit.prim))){valid=false;return 0;}
#endif
#if TI_PREPARE_GUIDES
        ti_store_primary(p,hit,media);
#if TI_MULTI_GUIDES
        // This sample has its own camera hit and medium stack, but it
        // contributes only to the lighting and surface emission averages.
        if(index!=0u)return 0;
#endif
#endif
#endif
    }
#endif
#if TI_RTXPT && TI_LOCAL_RESUME
    if(start>0u && index==0u)ti_rr_resume(p,signals);
#endif
#if TI_STRATIFY_GLASS && !TI_ROUGH_BASE
#if TI_OPEN_ONLY || TI_LOCAL_RESUME
    const bool cameraInAir=false;
#else
    bool cameraInAir=media.depth==0u;
#endif
#endif
    uint3 domains=asuint(settings.gates.xyz);
#if TI_PRIMARY_QUEUE && !TI_LOCAL_RESUME
    do{
        const uint bounce=0u;
#elif TI_PREPARE_GUIDES
    [loop]for(uint bounce=0u;bounce==0u;bounce++){
#else
    [loop]for(uint bounce=start;bounce<=settings.features.y+1u;bounce++){
#endif
#endif
        signals.segments=float(bounce+1u);
#if TI_SURFACE_ONLY || TI_OPEN_ONLY
        TiVolume v=(TiVolume)0;
#else
        TiVolume v=ti_volume(media);
#endif
        float distance=found?hit.t:3.402823466e38f;
#if TI_VOLUME_SPOT
        // Condition only the camera and specular segments. After a diffuse
        // vertex or a phase sample the existing free-flight estimate is valid.
        bool segmentSpot=atom && v.rate>0 && found && distance>0 && bounce<=settings.features.y;
        if(segmentSpot)radiance+=beta*ti_volume_spot_direct(v,origin,-view,distance,p,bounce,index,ti_current_ior(media));
#else
        const bool segmentSpot=false;
#endif
#if TI_POINT_PROGRAM && !TI_PREPARE_GUIDES
        // Hit-driven invocations do not carry the camera origin through
        // the payload. Only the first segment needs its exact origin.
        ti_program_segment(media.region,bounce==0u,asfloat(TI_RAW(2u)).xyz,-view,distance,p,index,beta,radiance);
#endif
        float free_path=3.402823466e38f;
#if (TI_SURFACE_ONLY && TI_FUSED_LOCAL) || TI_OPEN_ONLY || TI_NO_SCATTERING
        // Skip free-flight sampling and volume shadow rays in surface-only kernels.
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
        // Terminal visibility proves the analytic panel list is empty.
        // Specialize the loop only with the fixed level-zero sampler.
#if !TI_AREA_ONLY && !(TI_TERMINAL_VISIBILITY && TI_LINEAR_REPEAT)
        if(bounce>0){
            float3 panel=emission_weight*beta*ti_panels(receiver,receiver_n,-view,min(distance,free_path),prev_pdf,atom,v);
            radiance+=panel;
        }
#endif
        beta*=ti_beer(v,min(distance,free_path),false);
        if(!volume && !found){
            if(config.x!=0u){
                radiance+=ti_sky_miss(beta,-view,atom,prev_pdf,receiver,receiver_n,p,2u*bounce+1u);
            }
            break;
        }
        uint2 face=uint2(hit.obj,hit.prim);
        TiScatter x=(TiScatter)0;
#if TI_DECODED_AXIS
        float3 receiver_axis=0;
#endif
        float3 dn[2],departure=0;
        TiLobes l=(TiLobes)0;
        float eta=1;
#if !TI_RAW_VERTEX_KEYS
        float2 pair_u=ti_vertex_sample(p,domains.y,3u,bounce,index,settings.region.w);
#endif
        if(volume){
#if TI_RTXPT
            signals.rr_branch=0u;
#endif
#if TI_SPARSE_LIGHTING
            if(TI_FIRST_HIT(bounce)){
                if(!ti_begin_lighting(p,radiance,lighting_gain))return radiance;
            }
#endif
#if TI_VCM
            // Surface connections never replace a phase-function vertex.
            reserved=0;prior_connectable=false;
#endif
            if(bounce>settings.features.y)break;
#if TI_LAYERS
            ti_layer_vertex(p,bounce,radiance);
#endif
            beta*=v.albedo;
            hit.position=origin-view*free_path;
#if TI_PIXEL_PROBE
            path_layers[uint2(0,bounce+1u)]=float4(2,0,0,0);
            path_layers[uint2(2,bounce+1u)]=float4(hit.position,free_path);
            path_layers[uint2(4,bounce+1u)]=float4(v.albedo,0);
#endif
            hit.normal=view;
            face=uint2(~0u,~0u);
#if TI_NEE_FEEDBACK
            ti_at_vertex(bounce,true);
#endif
            TiConnection c=ti_connect(hit,true,true,p,bounce,index,(TiLobes)0,0,0,ti_current_ior(media),segmentSpot);
            x.pdf=0.079577471546f;
            if(c.weight>0){
                float3 direct=beta*x.pdf*ti_incident(c,x.pdf,v);
#if TI_NEE_FEEDBACK && !(TI_SHARC && TI_FRAME_SEED)
                ti_at_offer(p,2u*bounce,c.key,direct);
#endif
#if TI_PIXEL_PROBE
                path_layers[uint2(5,bounce+1u)]=float4(direct,1);
#endif
                radiance+=direct;
            }
#if TI_RAW_VERTEX_KEYS
            float2 pair_u=ti_vertex_sample(p,domains.y,3u,bounce,index,settings.region.w);
#endif
            x.dir=ti_phase_direction(pair_u);
            x.spread=1;
            origin=hit.position;
        }else{
#if !TI_DISTANT_PATH
            bool registered;
            float3 le=ti_mesh_emission(hit,-view,prev_pdf,atom,receiver,receiver_n,registered);
            radiance+=emission_weight*beta*le;
#if TI_NEE_FEEDBACK && !(TI_SHARC && TI_FRAME_SEED)
            if(registered && !atom)ti_at_offer(p,2u*bounce+1u,ti_at_hit_id,emission_weight*beta*le);
#endif
#endif
            float4 m[16],uv;
            if(!ti_path_material(hit,view,cone.x,frame,dn,m,uv,departure,TI_INLINE_PATH||TI_LOCAL_RESUME||bounce>0u)){
#if TI_LATE_SKY
                if(index==0u)ti_sky_guides(p,view);
#endif
                valid=false;
                break;
            }
#if TI_PIXEL_PROBE
            // Encode IDs as two exact 16-bit integers, even on GPUs that
            // flush denormals. Record evaluated material, not RR proxies.
            path_layers[uint2(0,bounce+1u)]=float4(1,hit.obj&65535u,hit.obj>>16u,m[1].x);
            path_layers[uint2(1,bounce+1u)]=float4(hit.prim&65535u,hit.prim>>16u,m[8].z,m[3].z);
            path_layers[uint2(2,bounce+1u)]=float4(hit.position,hit.t);
            path_layers[uint2(3,bounce+1u)]=float4(hit.normal,m[1].y);
            path_layers[uint2(4,bounce+1u)]=float4(m[0].rgb,1);
#endif
#if TI_NEE_FEEDBACK && TI_INLINE_PATH && !TI_LOCAL_RESUME
            // The inline camera returns only barycentrics. Reprojection and
            // spatial light selection need the position resolved above.
            if(bounce==0u)ti_at_begin(p,hit);
#endif
#if TI_STRATIFY_GLASS && !TI_ROUGH_BASE
            float3 glass_plane=departure;
#endif
#if !TI_ROUGH_BASE && !TI_DISTANT_PATH && !TI_REUSE_GUIDES
#if TI_FULL_PATH && !TI_SURFACE_ONLY && !TI_OPEN_ONLY && !TI_ORDERED_MATH && !TI_REUSE_EDGES && !defined(__spirv__)
            // The material already computed the plane used by ti_split_edge.
            // Discard it when the float attribute index may have rounded.
            if((hit.obj|hit.prim)>=0x01000000u)departure=0;
#else
            departure=0;
#endif
#endif
#if !TI_DISTANT_PATH
            if(!registered)radiance+=beta*m[2].rgb*m[2].w;
            if(TI_FIRST_HIT(bounce))signals.emission=beta*(registered?le:m[2].rgb*m[2].w);
            if((uint(m[1].w)&2u)!=0u){
                radiance+=beta*m[0].rgb;
#if TI_RTXPT
                if(signals.rr_branch>=ti_rr_tracking)ti_rr_receiver(p,hit.t,true,signals);
                if(TI_FIRST_HIT(bounce) && index==0u){
                    uint2 row=uint2(0,settings.region.y);
#if TI_LATE_SKY
                    secondary_out[p]=0;
                    secondary_out[p+2*row]=0;
#endif
                    float2 flow=ti_rtxpt_project(p,float4(hit.position+ti_rtxpt_delta(hit),1),0);
                    secondary_out[p+row]=float4(0,0,0,ti_rtxpt_depth(hit.position));
                    secondary_out[p+3*row]=float4(flow,0,0);
                }
#endif
                if(TI_FIRST_HIT(bounce))signals.emission+=beta*m[0].rgb;
                break;
            }
#endif
#if TI_LAYERS
            ti_layer_vertex(p,bounce,radiance);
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
#if TI_ORCA_RECONSTRUCT && TI_REUSE_GUIDES && !TI_FRAME_SEED && !TI_LOCAL_RESUME
            // Use the evaluated receiver, including its filtered specular/gloss
            // maps. A successful lookup bypasses the interface, lobes and NEE.
            float rough_alpha=ti_alpha(saturate(m[1].y));
            if(bounce==1u && !specular_primary && !atom && media.depth==0u &&
               ti_frame_diffuse(m,rough_alpha*rough_alpha) && all(beta>1e-5f)){
                float3 cached;
                uint row=objects.Load(88u+80u*hit.obj);
                if(ti_frame_lookup(hit.position,ti_shading_normal(m[12].xyz,hit.normal,view),row,cached)){
                    if(signals.rr_branch>=ti_rr_tracking)ti_rr_receiver(p,hit.t,true,signals);
                    radiance+=beta*cached;
                    break;
                }
            }
#endif
            TiInterface boundary=ti_surface_boundary(media,hit.obj,m[14].z>0,max(1.0f,m[3].z),m[8].w>0,m[1].w);
#if TI_SHARC && TI_FRAME_SEED
            // A reusable estimate has no outgoing view direction. Broaden
            // narrow update lobes without turning a delta into a rough BSDF.
            if(m[1].y>0.0f && m[8].z==0)m[1].y=max(m[1].y,0.4f);
#endif
            l=ti_material_lobes(m,hit.normal,view,boundary);
#if TI_RTXPT
            if(signals.rr_branch>=ti_rr_tracking)
                ti_rr_receiver(p,hit.t,m[1].y>=0.04f || l.diffuse+l.back+l.sheen>1e-5f,signals);
#endif
#if TI_NRC && !TI_PREPARE_GUIDES
            if(!atom && media.depth==0u && ti_nrc_stop(p,bounce,hit,l,view,m,beta,radiance))break;
#endif
#if TI_ORCA && !TI_LOCAL_RESUME && (!TI_ORCA_RECONSTRUCT || TI_FRAME_SEED)
            float alpha2=l.alpha.x*l.alpha.y;
#if !TI_ORCA_RECONSTRUCT
            if(bounce==0u)specular_primary=m[1].x>0.5f || alpha2<0.0016f || m[8].z>0 || m[8].w>0;
#endif
            if(bounce==1u && !specular_primary && !atom && media.depth==0u &&
               ti_frame_diffuse(m,alpha2) && all(beta>1e-5f)){
                uint material=objects.Load(88+80*hit.obj);
#if TI_FRAME_SEED
                seed.position=hit.position;
                seed.normal=l.n;
                seed.material=material;
#if TI_SHARC
                // ORCA receives the entire suffix independently of
                // the finite window used for SHaRC propagation.
                update.sum=0;
                update.weight=1;
#endif
                seed.prefix=radiance;
                seed.throughput=beta;
#else
                float3 suffix;
                if(ti_frame_lookup(hit.position,l.n,material,suffix)){
                    radiance+=beta*suffix;
                    break;
                }
#endif
            }
#endif
#if TI_SHARC && TI_FRAME_SEED
            // The sparse pass also learns from primary hits. Emission and
            // segment lights are view dependent and travel upstream only.
            if(bounce<=settings.features.y && media.depth==0u && m[8].z==0 && m[8].w==0 &&
               (m[1].y>0 || l.diffuse+l.back+l.sheen>0) && all(beta>1e-5f)){
                uint level=ti_rc_level(hit.position);
                uint id=ti_rc_insert(ti_rc_surface(hit.position,hit.normal,level));
                float3 tint=ti_rc_material(m,l.eta);
                uint rng=ti_pcg(p.x+settings.region.x*p.y);
                rng=ti_pcg(rng^ti_pcg(settings.region.w)^ti_pcg(bounce));
                float3 suffix;
                if(bounce>=(2u+(rng&1u)) && ti_sharc_lookup(id,suffix)){
                    radiance+=beta*suffix*tint;
                    break;
                }
                update.current=id;
                update.beforeDirect=radiance;
                update.arrival=beta*tint;
            }
#elif TI_SHARC
            // Judge the incoming footprint at each indirect receiver. An
            // earlier glossy event need not disqualify a later broad ray.
            if(bounce>0u && media.depth==0u && bounce<settings.features.y &&
               m[8].z==0 && m[8].w==0 && l.diffuse+l.back+l.sheen>0){
                uint level=ti_rc_level(hit.position);
                float side=ti_rc_side(level);
                if(hit.t>side*sqrt(3.0f) && cone.x>3.5f*side){
                    float3 cached;
                    if(ti_sharc_lookup(ti_rc_find(ti_rc_surface(hit.position,hit.normal,level)),cached)){
                        radiance+=beta*cached*ti_rc_material(m,l.eta);
                        break;
                    }
                }
            }
#endif
#if !TI_STANDALONE && !TI_FILM_SINGLE && !TI_LOCAL_SINGLE
            // The adaptive tail can branch on an indirect glossy interface.
            // Decide before drawing any outgoing direction or emitter here.
            // Never condition the branching factor on an observed bright hit.
            if(bounce==1u && TI_RAW(5).w!=0u && any(fraction>0) &&
                max(m[1].x,m[8].z)>0 && max(l.alpha.x,l.alpha.y)<0.25f)
                signals.split=true;
#endif
            float3 matte;
            if(TI_FIRST_HIT(bounce)){
#if TI_REUSE_GUIDES
#if TI_RTXPT
#if !TI_SPARSE_LIGHTING
                ti_rr_add_emission(p,signals.emission);
#endif
                if(index==0u){
                    ti_rr_resume(p,signals);
                    if(signals.rr_branch!=0u)ti_rr_set_track(p,0u,0);
                }
#endif
#else
                ti_primary_guides(p,index,hit,view,m,l,media,boundary,dn,signals);
#if TI_PREPARE_GUIDES
#if TI_ORCA_RECONSTRUCT
                // Prefer receivers that can generate a reusable suffix.
                // No radiance or next-hit information participates.
                float chance=media.depth==0u && m[8].z==0 && m[8].w<=0 ? saturate(l.diffuse+l.back) : 0;
                nee_output.Store(ti_at_pixel(p)+20u,asuint(chance));
#endif
#if TI_SPARSE_LIGHTING
                if(!ti_has_lighting(p))return radiance;
#endif
                ti_rr_suspend(p,signals);
                return 0;
#endif
#endif
#if TI_SPARSE_LIGHTING
                if(!ti_begin_lighting(p,radiance,lighting_gain))return radiance;
#endif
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
#if TI_LAYERS && TI_DEFER_VISIBILITY
            float3 layerDiffuse=0;
            float3 layerSky=0;
#endif
            float local_weight=1.0f;
            TiConnection c=(TiConnection)0;
#if TI_INLINE_PATH
            bool transmit=l.glass>0||m[10].w>0;
#if TI_DECODED_AXIS
            // The resumed hit gets its normal in ti_path_material. Use that
            // same normal for the light draw and complementary sky MIS.
            receiver_axis=(TI_RAW(17).x!=0u && transmit)?0:hit.normal;
#endif
#endif
            // An ideal dielectric without other lobes contributes only
            // through its delta continuation, not a sampled light direction.
#if TI_STRATIFY_GLASS && !TI_SURFACE_ONLY && !TI_OPEN_ONLY && !TI_ROUGH_BASE
            bool solidDelta=l.thin==0u && l.glass==1 && l.alpha.y==0 &&
                l.coat==0 && l.sheen==0 && l.residual==0;
#else
            const bool solidDelta=false;
#endif
            if(local_weight>0 && settings.region.z!=0u
#if TI_REUSE_GUIDES && TI_SIMPLE_LOBES
               && !(l.glass==1 && l.alpha.y==0)
#else
               && !solidDelta
#endif
            ){
#if TI_REUSE_GUIDES || (TI_SHARC && TI_FRAME_SEED)
                c=ti_propose(hit,false,l.glass>0||m[10].w>0,p,bounce,index,l,view,departure,ti_current_ior(media));
#elif TI_INLINE_PATH
                {
                    c=ti_propose(hit,false,transmit,p,bounce,index,l,view);
                }
#elif TI_DISTANT_PATH && TI_STANDARD && TI_SURFACE_ONLY
                // Keep the draw, density and MIS intact. Only visibility
                // for an identically zero response can be discarded.
                c=ti_propose(hit,false,l.glass>0||m[10].w>0,p,bounce,index,l,view);
                if(c.weight>0){
                    if(ti_lit_side(ti_direct_normal(hit,l,c),l.n,c.ray.direction,m[10].w)){
#if TI_THIN_DIRECT
                        c.ray.emission*=ti_direct_visibility(hit,c,departure,ti_current_ior(media));
#else
                        c.weight*=ti_direct_visibility(hit,c,departure,ti_current_ior(media)).x;
#endif
                    }else c.weight=0;
                }
#elif TI_DEFER_RAW_SHADOW
#if TI_SEALED_RECEIVER_ACTIVE
                // The closed shell blocks every sampled emitter from this region.
                // BSDF continuation still handles refraction and keeps its MIS.
                if(!ti_sealed_receiver(hit))
#endif
                    c=ti_propose(hit,false,l.glass>0||m[10].w>0,p,bounce,index,l,view,departure,ti_current_ior(media));
#else
                c=ti_connect(hit,false,l.glass>0||m[10].w>0,p,bounce,index,l,view,departure,ti_current_ior(media));
#endif
            }
#if TI_DEFER_VISIBILITY
            float3 nee=0;
#endif
#if TI_VISIBILITY_FIRST
            bool lit=c.weight>0;
            if(lit){
                lit=ti_lit_side(ti_direct_normal(hit,l,c),l.n,c.ray.direction,m[10].w);
                if(lit)lit=ti_direct_visibility(hit,c,departure,ti_current_ior(media)).x>0.0f;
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
                float3 li=local_weight*ti_incident(c,density,outgoing);
#if TI_PAIRED_RESPONSE
                nee=beta*li;
#else
                float3 contribution=beta*li*ti_response(m,l,ti_direct_normal(hit,l,c),view,d,false,matte);
#if TI_DEFER_VISIBILITY
#if TI_LAYERS
                layerDiffuse=saturate(beta*li*matte/max(contribution,1e-30f));
#endif
                nee=contribution;
#else
#if TI_INLINE_PATH
#if TI_VISIBILITY_FIRST
                float visibility=any(contribution>0)?1.0f:0.0f;
#elif TI_THIN_DIRECT
                float3 visibility=0;
                if(any(contribution>0))visibility=ti_direct_visibility(hit,c,departure,ti_current_ior(media));
#else
                // Resolve angular response, material, IES and attenuation
                // before issuing a shadow ray. Never prune by brightness.
                float visibility=0;
                if(any(contribution>0))visibility=ti_direct_visibility(hit,c,departure,ti_current_ior(media));
#endif
                contribution*=visibility;
                matte*=visibility;
#endif
#if TI_NEE_FEEDBACK && !(TI_SHARC && TI_FRAME_SEED)
                ti_at_offer(p,2u*bounce,c.key,contribution);
#endif
#if TI_LAYERS
                if(bounce==0u)ti_layer_light(p,contribution,beta*li*matte,dot(d,hit.normal)<0);
#endif
#if TI_PIXEL_PROBE
                path_layers[uint2(5,bounce+1u)]=float4(contribution,1);
#endif
                radiance+=contribution;
#endif
                if(TI_FIRST_HIT(bounce))signals.diffuse+=beta*li*matte;
#endif
            }
#if TI_RAW_VERTEX_KEYS
            // Draw the continuation direction where it is used so the
            // sample does not stay live through direct-light evaluation.
            float2 pair_u=ti_vertex_sample(p,domains.y,3u,bounce,index,settings.region.w);
#endif
            float2 choices=ti_vertex_sample(p,domains.x,2u,bounce,index,settings.region.w);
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
            // Preserve the nearby reflect/transmit coverage for thin or
            // glossy interfaces and for a camera already in a medium.
#if TI_GUIDE_SUFFIX
            const float reflectionProposal=0;
            const bool stratifyFresnel=false;
#else
            float reflectionProposal=0;
            bool stratifyFresnel=false;
            if(l.glass==1 && l.eta!=1){
                if(bounce<2u && m[1].y<0.04f){
                    // A smooth solid usually transmits nearly all incident
                    // energy. Its first two interfaces use physical Fresnel
                    // probabilities within the temporal strata.
                    stratifyFresnel=cameraInAir && l.thin==0u && m[1].y==0;
                    reflectionProposal=stratifyFresnel?0:0.5f;
#if !TI_SPARSE_LIGHTING
                    // Only dual motion on a smooth first interface can
                    // request the extra reflection stratum. Keep at least
                    // one for transmission. ti_sample_lobe applies F / p
                    // or (1-F) / (1-p) without changing the physical PDF.
                    [branch]if(bounce==0u && m[1].y==0 && settings.features.z==1u){
                        float4 dualGuide=secondary_out[p+uint2(0,2*settings.region.y)];
                        if(dualGuide.w==2.f && !stratifyFresnel)reflectionProposal+=0.25f*dualGuide.z;
                        if(dualGuide.w==ti_rr_sky_sheet){
                            // The reflected delta is complete. Spend the
                            // path on transmission and restore its physical
                            // mass, which ti_atom includes in the PDF.
#if TI_LAYERS
#if TI_DEFER_VISIBILITY
                            layerSky=beta*dualGuide.xyz;
#else
                            ti_layer_light(p,beta*dualGuide.xyz,0,false);
#endif
#endif
                            radiance+=beta*dualGuide.xyz;
                            beta*=1.f-ti_interface_f(l,ti_view_cosine(view,l.n));
                            choices.y=1.f;
                            reflectionProposal=0;
                        }
                    }
#endif
                }
                // A rough thin sheet transmits straight through. Give this
                // delta event three strata, and its glossy reflection one.
                else if(bounce==0u && l.thin!=0u && m[1].y<0.125f)reflectionProposal=0.25f;
            }
#endif
            if(stratifyFresnel){
                // Each four-sample group covers both Fresnel decisions
                // without imposing a spatial grid on the noisy signal.
                uint ordinal=settings.region.w*settings.features.z+index;
                uint key=ti_pcg(settings.options.x^ti_pcg(ordinal>>2u));
                key=ti_pcg(ti_pcg(key^p.x)^p.y);
                uint rank=key^ordinal;
                choices.y=0.5f*(float((rank>>bounce)&1u)+choices.y);
            }else if(reflectionProposal>0){
                uint key=ti_pcg(settings.options.x^ti_pcg(settings.region.w)^ti_pcg(index>>2u));
                key=ti_pcg(ti_pcg(key^(p.x>>1u))^(p.y>>1u));
                // Two distinct rows from {x, y, x xor y} give a bijection.
                uint a=p.x&1u,b=p.y&1u;
                uint rot=(key>>3u)%3u;
                uint u=rot==0u?a:rot==1u?b:a^b;
                uint v=rot==0u?b:rot==1u?a^b:a;
                uint dir=(key&4u)==0u?u|(v<<1u):v|(u<<1u);
                float3 camera=hit.position-asfloat(TI_RAW(2u)).xyz;
                float3 incident=TI_RAW(6u).y!=0u?normalize(camera):view;
                float diameter=ti_camera_cone(hit.position).x;
                float area=dot(glass_plane,incident);
                bool spans_quad=area*area>=4*diameter*diameter*hit.longest_edge_sq;
                if(!spans_quad || l.alpha.y>0 || (index|3u)<settings.features.z)dir=(a^b)|(b<<1u);
                uint rank=dir^key^index;
                if(reflectionProposal!=0.5f){
                    // Reserve key bit 1 for the next interface. Otherwise
                    // observing a reflection also predicts its next event.
                    uint phase=((dir>>1u)^(key>>6u)^(index>>1u))&1u;
                    choices.y=0.25f*(float((rank&1u)*2u+phase)+choices.y);
                }else choices.y=0.5f*(float((rank>>bounce)&1u)+choices.y);
            }
            float correction;
            [branch]if(solidDelta && reflectionProposal==0 && choices.x<1){
                x=ti_sample_smooth_solid(l,hit.normal,view,choices.y);
                correction=1;
            }else{
#if TI_NEE_FEEDBACK
                x=ti_at_sample(lightGuide,l,hit.normal,view,pair_u,choices,reflectionProposal,correction);
#else
                x=ti_sample_lobe(l,hit.normal,view,pair_u,choices,false,reflectionProposal,correction);
#endif
            }
#elif TI_NEE_FEEDBACK
            float unused;
            x=ti_at_sample(lightGuide,l,hit.normal,view,pair_u,choices,0,unused);
#else
            x=ti_sample_bsdf(l,hit.normal,view,pair_u,choices);
#endif
#endif
#if TI_DEFER_VISIBILITY
            // Evaluate both responses before tracing visibility so the
            // material does not stay live across traversal. A rejected
            // continuation still contributes its direct illumination.
            float3 f=0;
#if TI_PAIRED_RESPONSE
            [loop]for(uint i=0u;i<2u;++i){
                bool direct=i==0u;
                if(direct?c.weight<=0:x.pdf<=0)continue;
                float3 normal=direct?ti_direct_normal(hit,l,c):hit.normal;
                float3 response=ti_response(m,l,normal,view,direct?c.ray.direction:x.dir,
                                            !direct && x.delta!=0u,matte);
                if(direct){
                    if(TI_FIRST_HIT(bounce))signals.diffuse+=nee*matte;
#if TI_LAYERS
                    layerDiffuse=saturate(matte/max(response,1e-30f));
#endif
                    nee*=response;
                }else f=response;
            }
#else
#if TI_DEFER_RAW_SHADOW && TI_SAMPLE_GLASS_WEIGHT
            bool glass_weight=x.glass_part!=0u && l.glass==1 && l.tail.x>0 && l.thin==0 &&
                m[1].x<=0 && m[8].z>=1 && l.coat==0 && l.sheen==0;
            if(x.pdf>0){
                [branch]if(glass_weight){
                    matte=0;
                    f=ti_sampled_glass_weight(m,l,x);
                }else f=ti_response(m,l,hit.normal,view,x.dir,x.delta!=0u,matte);
            }
#else
            if(x.pdf>0)f=ti_response(m,l,hit.normal,view,x.dir,x.delta!=0u,matte);
#endif
#endif
#if TI_DEFER_RAW_SHADOW
            if(x.pdf>0){
                if(TI_FIRST_HIT(bounce))fraction=saturate(matte/max(1e-30f,f));
#if TI_SAMPLE_GLASS_WEIGHT
                beta*=glass_weight?f:f/x.pdf;
#else
                beta*=f/x.pdf;
#endif
#if TI_STRATIFY_GLASS && !TI_ROUGH_BASE
                beta*=correction;
#endif
            }
#endif
#if TI_THIN_DIRECT && !(TI_SURFACE_OFFSET && TI_HIT_DRIVEN)
            if(any(nee>0))nee*=ti_direct_visibility(hit,c,departure,ti_current_ior(media)
#if TI_SURFACE_OFFSET
                                                ,true
#endif
                                                );
#elif TI_SURFACE_OFFSET
#if !TI_HIT_DRIVEN
            if(any(nee>0))nee*=ti_direct_visibility(hit,c,departure,ti_current_ior(media),true);
#endif
#else
            if(any(nee>0))nee*=ti_direct_visibility(hit,c,departure,ti_current_ior(media));
#endif
#if TI_NEE_FEEDBACK && !(TI_SHARC && TI_FRAME_SEED)
            ti_at_offer(p,2u*bounce,c.key,nee);
#endif
#if TI_LAYERS
            if(bounce==0u)ti_layer_light(p,nee+layerSky,nee*layerDiffuse,any(nee>0) && dot(c.ray.direction,hit.normal)<0);
#endif
#if TI_PIXEL_PROBE
            path_layers[uint2(5,bounce+1u)]=float4(nee,1);
#endif
            radiance+=nee;
            if(x.pdf<=0)break;
#else
            if(x.pdf<=0)break;
#if TI_SAMPLE_GLASS_WEIGHT
            bool glass_weight=x.glass_part!=0u && l.glass==1 && l.tail.x>0 && l.thin==0 &&
                m[1].x<=0 && m[8].z>=1 && l.coat==0 && l.sheen==0;
            float3 f;
            [branch]if(glass_weight){
                matte=0;
                f=ti_sampled_glass_weight(m,l,x);
            }else
                f=ti_response(m,l,hit.normal,view,x.dir,x.delta!=0u,matte);
#else
            float3 f=ti_response(m,l,hit.normal,view,x.dir,x.delta!=0u,matte);
#endif
#endif
            if(TI_FIRST_HIT(bounce)){
#if !TI_DEFER_RAW_SHADOW
                fraction=saturate(matte/max(1e-30f,f));
#endif
                primary=radiance;
#if TI_LAYERS
                ti_layer_scatter(p,radiance,fraction,x.through!=0u);
#endif
            }
#if TI_RTXPT
            ti_rr_scatter(x,m[1].y,signals);
#endif
#if TI_ORCA_RECONSTRUCT && !TI_LOCAL_RESUME && !TI_PREPARE_GUIDES
            // Follow the sampled event. Preserve narrow reflections even on
            // mixed surfaces. Only a full diffuse spread permits reuse.
            if(bounce==0u)specular_primary=x.delta!=0u || x.spread<1.0f || m[8].z>0 || m[8].w>0;
#endif
#if !TI_DEFER_RAW_SHADOW
#if TI_SAMPLE_GLASS_WEIGHT && !TI_DEFER_VISIBILITY
            beta*=glass_weight?f:f/x.pdf;
#else
            beta*=f/x.pdf;
#endif
#if TI_STRATIFY_GLASS && !TI_ROUGH_BASE
            beta*=correction;
#endif
#endif
            if(x.through!=0u && !ti_cross(media,boundary,hit.obj)){valid=false;break;}
#if TI_POINT_PROGRAM
            if(x.through!=0u)media.region=ti_program_cross(media.region,uint(m[14].x),m[14].z>0);
#endif
#if TI_SURFACE_OFFSET
            // Preserve the contact tests at dielectric boundaries and
            // inside solids, including genuine exits at a folded edge.
            if(m[8].w<=0 && !(bounce>0u && media.depth>0u)){
                origin=hit.position+hit.normal*(x.through!=0u?-hit.normal_offset:hit.normal_offset);
                face=uint2(~0u,~0u);
            }else
#endif
            {
#if TI_SOLID_LAUNCH_BOUND
                if(m[8].w>0 && hit.launch_interior){
                    float3 normal=x.through!=0u?-hit.normal:hit.normal;
                    float error=ti_solid_launch_error(hit.position,normal);
                    precise float3 start=hit.position+normal*error;
                    origin=start;
                }else
#endif
                origin=ti_scatter_origin(hit,x.through!=0u,m[8].w>0,view,bounce>0u && media.depth>0u);
            }
            eta=x.through!=0u && l.thin==0u?l.eta:1;
        }
#if TI_PIXEL_PROBE
        if(any(beta>0))path_layers[uint2(6,bounce+1u)]=float4(x.dir,1u+x.through+2u*x.delta);
#endif
#if TI_SHARC && TI_FRAME_SEED
        ti_rc_contribute(update,radiance);
        ti_rc_advance(update,beta);
        radiance=0;
        if(!any(beta>0))break;
        beta=1;
#else
        if(!any(beta>0))break;
#endif
#if TI_ROULETTE
        // Continuations from shaded indirect vertices get one independent
        // draw per outgoing segment, before observing its next hit.
        // Protect each transmission through a stack independently. The
        // next scatter makes a new decision, including after a queue cut.
#if TI_TUNE_ROULETTE
        if(bounce>=1u+TI_RAW(23).y && !x.glass_transmission){
#else
        if(bounce>=1u && !x.glass_transmission){
#endif
            float p_continue=ti_survival(beta);
            uint key=ti_pcg(settings.options.x^0xcef01327u^settings.region.w);
            key=ti_pcg(ti_pcg(ti_pcg(key^p.x)^p.y)^index);
            if(ti_unit(ti_pcg(key^bounce))>=p_continue)break;
            beta/=p_continue;
        }
#endif
#ifdef TI_POINT_REFLECTION
        // A host-side image is visible through a chain of optical events.
        // A diffuse or volume event breaks that chain for good.
        if(x.delta==0u && x.spread>=1.0f)media.image=ti_indirect;
        else if(x.through==0u && media.image==0u)media.image=ti_reflected;
#endif
#if TI_HIT_DRIVEN
        ti_pack_ray(path,addr,bounce,media,x,frame,view,l,dn,face,departure,cone,eta,beta,radiance,origin,signals,hit);
        return;
    }while(false);
    path.words[1]=uint4(asuint(radiance),ti_end|(valid?0u:ti_invalid));
}
#else
#if TI_HIT_QUEUE
        if(bounce==TI_LOCAL_SPLIT && !signals.split){
            uint tile=ti_local_tile(p);
            uint rank;
            local_counts.InterlockedAdd(tile*4,1u,rank);
            uint slot=ti_local_slot(tile,rank);
            uint addr=ti_side_address(slot);
            path_state.Store(slot,p.x+p.y*settings.region.x);
            TiRayState path;
            ti_pack_ray(path,addr,bounce,media,x,frame,view,l,dn,face,departure,cone,eta,beta,radiance,origin,signals,hit);
            [unroll]for(uint i=0;i<5u;i++)path_state.Store4(ti_payload_address(slot,i),path.words[i]);
            pending=true;
            return 0;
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
#ifdef TI_POINT_REFLECTION
        bool reflected=media.image==ti_reflected && (TI_POINT_REFLECTION);
#endif
#if TI_TERMINAL_VISIBILITY
        // Continue to apply closest-ray alpha cutoffs and self-hit rejection.
        // A miss still needs the original sky and MIS evaluation.
        bool terminal=bounce==settings.features.y;
        bool visibility_only=terminal;
#ifdef TI_POINT_REFLECTION
        // The first accepted candidate need not be the closest blocker.
        visibility_only=visibility_only && !reflected;
#endif
        found=ti_trace_from(origin,x.dir,0,3.402823466e38f,255u,face,enclosing,target,departure,visibility_only);
#else
        found=ti_trace_from(origin,x.dir,0,3.402823466e38f,255u,face,enclosing,target,departure);
#endif
#ifdef TI_POINT_REFLECTION
        // Run before saving a compact continuation. The preceding origin
        // and exact segment length may no longer exist after the hand-off.
        [branch] if(reflected)
            ti_program_reflection(media.region,origin,x.dir,found?target.t:3.402823466e38f,beta,radiance);
#endif
#if TI_TERMINAL_VISIBILITY
        if(found && terminal){
            signals.segments=float(bounce+2u);
            break;
        }
#endif
#if TI_ROULETTE && TI_FILTERED_PATH && TI_SURFACE_ONLY && !TI_LOCAL && !TI_FRAME_CACHE
        if(bounce==0u && found && x.delta==0u && TI_RAW(4).y!=0u
#if TI_TUNE_ROULETTE
           && TI_RAW(23).y==0u
#endif
        ){
            float survive=ti_first_receiver(p,index,beta);
            if(survive==0){
                signals.segments=2.f;
                signals.distance=min(65504.f,target.t);
                break;
            }
            beta/=survive;
        }
#endif
#if !TI_RESOLVE_AT_MATERIAL
#if TI_LOCAL && !TI_LOCAL_RESUME && ((TI_STANDARD && (TI_NO_MAPS || TI_ROUGH_BASE)) || TI_LINEAR_MAPS)
        // No differential needs the next normal before the split.
        if(found && (bounce!=TI_LOCAL_SPLIT || keep_inline))ti_resolve_geometry(target,x.dir,true);
#else
#ifdef TI_REORDER_HIT
        // Repack surviving lanes before decoding the next hit. The bit
        // separates final hits from paths that can scatter again.
        if(found)TI_REORDER_HIT(bounce>=settings.features.y);
#endif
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
#elif TI_SHARC
        if(found)cone=ti_advance_cone(cone,target.t,x.spread,eta);
#endif
#if TI_DIRECT_ESCAPE
        // In this surface-only path there is no volume or finite light on
        // the open segment. Consume the previous vertex's MIS inputs here
        // instead of carrying them and the missed lanes around the loop.
        if(!found){
            signals.segments=float(bounce+2u);
            if(bounce==0u)signals.distance=65504.0f;
#if TI_POINT_PROGRAM
            ti_program_segment(media.region,false,hit.position,x.dir,3.402823466e38f,p,index,beta,radiance);
#endif
            if(config.x!=0u){
                radiance+=ti_sky_miss(beta,x.dir,x.delta!=0u,x.pdf,
                    hit.position,ti_proposal_axis(hit,false),p,2u*bounce+3u);
            }
            break;
        }
#else
        receiver=hit.position;
#if TI_DECODED_AXIS && TI_INLINE_PATH
        receiver_n=receiver_axis;
#else
        receiver_n=ti_proposal_axis(hit,volume);
#endif
#endif
#if TI_NEE_FEEDBACK
        // The inline camera path can defer hit interpolation to this point.
        if(found){
#if TI_NEE_SEGMENT_FOOTPRINT
            ti_at_scatter(target.t,target.t*x.spread);
#else
            ti_at_scatter(target.t,cone.x);
#endif
        }
#endif
        hit=target;
        view=-x.dir;
        prev_pdf=x.pdf;
        atom=x.delta!=0u;
#if TI_RAW_SINGLE_DISPATCH && TI_NEE_FEEDBACK
        // Match ti_at_resume at the old Local cut after the second scatter.
        // The queued format reserves two distance bits for the local draw count.
        if(bounce==1u && found && !signals.split){
            ti_at_length=asfloat(asuint(ti_at_length)&~3u);
            ti_at_seed=0;
        }
#endif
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
#if TI_PRIMARY_QUEUE && !TI_LOCAL_RESUME
        // At this cut every surviving hit was queued. Resolve the sky
        // miss using the same MIS weight as the next loop iteration.
        if(config.x!=0u){
            radiance+=ti_sky_miss(beta,-view,atom,prev_pdf,receiver,receiver_n,p,2u*bounce+3u);
        }
    }while(false);
#else
    }
#endif
#if TI_PRIMARY_QUEUE && TI_LOCAL_RESUME
    ti_finish_guides(local_address,signals,primary,fraction);
#endif
#if TI_FRAME_SEED && TI_SHARC
    if(valid){
        ti_rc_contribute(update,radiance);
        ti_rc_measure(update.meter);
    }
#if TI_ORCA
    radiance=update.sum;
#endif
#endif
#if TI_FRAME_SEED && TI_ORCA
    if(valid && all(seed.throughput>0))ti_frame_insert(seed,radiance);
#endif
    signals.diffuse+=fraction*(radiance-primary);
#if TI_SPARSE_LIGHTING
    radiance*=lighting_gain;
#endif
#if TI_GUIDING
    float3 indirect=fraction*(radiance-primary);
    if(index==0u && valid && all(isfinite(indirect)))
        guide_out[p]=float4(signals.proposal,max(0,ti_luma(indirect)));
#endif
    return radiance;
}

#endif
