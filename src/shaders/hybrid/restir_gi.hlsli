// Tileink scene bridge to NVIDIA RTXDI v3.2's external GI headers.
#include "Rtxdi/Utils/RandomSamplerState.hlsli"
#define RTXDI_GI_RESERVOIR_BUFFER gi_records
static const float2 hy_gi_offsets[8]={
    float2(0.25f,0.65f),float2(-0.55f,-0.10f),float2(0.74f,-0.35f),float2(-0.21f,0.31f),
    float2(-0.66f,0.47f),float2(0.09f,-0.78f),float2(0.49f,0.12f),float2(-0.35f,-0.58f)
};
#define RTXDI_NEIGHBOR_OFFSETS_BUFFER hy_gi_offsets

struct RAB_Surface {
    float3 position;
    float3 shading;
    float3 geometry;
    float depth;
    uint2 identity;
    uint2 material;
};

RAB_Surface RAB_EmptySurface(){return (RAB_Surface)0;}
RAB_Surface RAB_GetGBufferSurface(int2 xy,bool previous){
    if(any(xy<0) || any(xy>=int2(HY_SIZE)))return RAB_EmptySurface();
    uint2 p=uint2(xy);
#if HY_GI_CANDIDATE_BUFFER && !defined(__spirv__) && !HY_SOFTWARE
    if(previous){
        // Candidate generation wrote zero depth for every invalid receiver.
        // Carry the same admission decision through the previous GI bank.
        uint bank=1u-(gi_options.Load(8u)&1u);
        float4 world=gi_positions[hy_plane(p,bank)];
        if(world.w<=0 || world.w>=HY_NRD_RANGE)return RAB_EmptySurface();
        RAB_Surface saved;
        saved.position=world.xyz;
        saved.shading=TI_LOAD(previous_g,p).xyz;
        saved.depth=world.w;
        saved.identity=uint2(TI_LOAD(receivers,hy_plane(p,1u)).xy);
#if HY_COMPACT || HY_TAGGED
        uint tag=asuint(TI_LOAD(previous_g,hy_tile(p,1u)).w);
        saved.geometry=TI_LOAD(receivers,p).xyz;
        saved.material=uint2(((tag>>14u)&0x3fffu)+1u,(tag>>4u)&1023u);
#else
        float4 ids=TI_LOAD(previous_g,hy_tile(p,5u));
        saved.geometry=TI_LOAD(previous_g,hy_tile(p,4u)).xyz;
        saved.material=uint2(uint(ids.w)+1u,uint(ids.y));
#endif
        return saved;
    }
#endif
    HySurface m;
    if(previous)m=hy_load(previous_g,p);
    else m=hy_load(gbuf,p);
    if(m.live<=0 || m.transmit>0 || !any(hy_diffuse(m)>0) || m.depth<=0 || m.depth>=HY_NRD_RANGE)
        return RAB_EmptySurface();
    RAB_Surface s;
    uint prev=1u-(gi_options.Load(8u)&1u);
    s.position=previous?gi_positions[hy_plane(p,prev)].xyz:TI_LOAD(receivers,hy_plane(p,3u)).xyz;
    s.shading=m.n;
    s.geometry=m.g;
    s.depth=m.depth;
    s.identity=uint2(TI_LOAD(receivers,hy_plane(p,1u)).xy);
    s.material=uint2(uint(m.slot)+1u,uint(m.row));
    return s;
}
float RAB_GetSurfaceLinearDepth(RAB_Surface s){return s.depth;}
float3 RAB_GetSurfaceWorldPos(RAB_Surface s){return s.position;}
float3 RAB_GetSurfaceNormal(RAB_Surface s){return s.shading;}
bool RAB_IsSurfaceValid(RAB_Surface s){return s.depth>0;}
uint2 RAB_GetMaterial(RAB_Surface s){return s.material;}
bool RAB_AreMaterialsSimilar(uint2 a,uint2 b){return a.x!=0u && all(a==b);}
int2 RAB_ClampSamplePositionIntoView(int2 p,bool previous){return clamp(p,0,int2(HY_SIZE)-1);}

float hy_gi_cosine(RAB_Surface s,float3 direction) {
    return dot(s.geometry,direction)>0?max(0,dot(s.shading,direction)):0;
}
float RAB_GetGISampleTargetPdfForSurface(float3 position,float3 radiance,RAB_Surface s) {
    float3 d=hy_unit(position-s.position,0);
    return hy_gi_cosine(s,d)*ti_luma(radiance);
}
bool RAB_ValidateGISampleWithJacobian(inout float j) {
    return isfinite(j) && j>=0.1f && j<=10.0f;
}
#if defined(__spirv__) && HY_GI_CANDIDATE_BUFFER && !HY_SOFTWARE
// Vulkan terminates on the first confirmed hit. Keep candidate distance and
// endpoint work on the matching instances (see the ReSTIR GI timing report).
bool hy_gi_endpoint_visible(RAB_Surface s,float3 direction,float distance,uint2 endpoint){
    RayDesc ray;
    ray.Origin=s.position;
    ray.Direction=direction;
    ray.TMin=0;
    ray.TMax=distance;
#ifdef TI_DIRECT_MASK
    const uint mask=TI_SECONDARY_MASK;
#else
    const uint mask=8u;
#endif
    TI_RAY_QUERY(RAY_FLAG_ACCEPT_FIRST_HIT_AND_END_SEARCH | RAY_FLAG_FORCE_NON_OPAQUE) q;
    q.TraceRayInline(scene_as,0u,mask,ray);
    while(q.Proceed()){
        if(q.CandidateType()!=CANDIDATE_NON_OPAQUE_TRIANGLE)continue;
        uint2 id=uint2(TI_CANDIDATE_OBJECT(q),TI_CANDIDATE_TRIANGLE(q));
        if(all(id==s.identity) || all(id==endpoint))continue;
        float2 uv=q.CandidateTriangleBarycentrics();
        if(id.x==s.identity.x || id.x==endpoint.x){
            float t=q.CandidateTriangleRayT();
            if(ti_self(id,uv,s.identity,direction*t,s.position,endpoint,
                       (distance-t)*direction,s.position+distance*direction,s.geometry))continue;
        }
        if(ti_coverage(id.x,id.y,uv,true TI_CANDIDATE_UV(q))>0.0f)q.CommitNonOpaqueTriangleHit();
    }
    return q.CommittedStatus()==COMMITTED_NOTHING;
}
#endif

float hy_gi_visibility(RAB_Surface s,float3 target,float3 targetNormal,uint2 endpoint=~0u) {
    float3 offset=target-s.position;
    float distance=length(offset);
    if(!(distance>0))return 0;
    float3 d=offset/distance;
#if defined(__spirv__) && HY_GI_CANDIDATE_BUFFER && !HY_SOFTWARE
    if(endpoint.x!=~0u)return hy_gi_endpoint_visible(s,d,distance,endpoint)?1.0f:0.0f;
#endif
    // History requires the same scene geometry. Only test blockers before
    // the receiver, without treating the saved surface as an occluder.
    // A positional error at the far plane is amplified at grazing angles.
    float scale=max(distance,max(max(abs(target.x),abs(target.y)),abs(target.z)));
    float epsilon=endpoint.x==~0u?9.53674316e-7f*scale/max(0.02f,abs(dot(d,targetNormal))):0;
    TiHit hit;
    return epsilon>=distance ||
        !ti_trace_from(s.position,d,0,distance-epsilon,8u,s.identity,~0u,hit,s.geometry,true,false,endpoint)?1.0f:0.0f;
}
bool RAB_GetConservativeVisibility(RAB_Surface s,float3 target) {
    return hy_gi_visibility(s,target,0)>0;
}
bool RAB_GetTemporalConservativeVisibility(RAB_Surface now,RAB_Surface previous,float3 target) {
    return RAB_GetConservativeVisibility(now,target);
}

// Use the documented basic normalization and an explicit final visibility ray.
// There is no previous-frame BVH at this stage.
#define RTXDI_GI_ALLOWED_BIAS_CORRECTION RTXDI_BIAS_CORRECTION_BASIC
#include "Rtxdi/GI/Reservoir.hlsli"

#if HY_GI_ONLY_CANDIDATE || HY_GI_CANDIDATE_BUFFER
// Reuse the app bits and padding in the RTXDI 3.2 ABI. A zero object code
// means absent provenance. Unrepresentable hits still shade the current frame.
uint2 hy_gi_endpoint(RTXDI_PackedGIReservoir packed) {
    uint extension=asuint(packed.unused);
    uint object=(packed.packed_miscData_age_M>>16u)|((extension&255u)<<16u);
    return object==0u?~0u:uint2(object-1u,extension>>8u);
}

void hy_gi_store(RTXDI_GIReservoir record,uint2 endpoint,RTXDI_ReservoirBufferParameters layout,uint2 p,uint bank) {
    bool fits=endpoint.x<0xffffffu && endpoint.y<0x1000000u;
    uint object=fits?endpoint.x+1u:0u;
    RTXDI_PackedGIReservoir packed=RTXDI_PackGIReservoir(record,object<<16u);
    packed.unused=fits?asfloat((endpoint.y<<8u)|(object>>16u)):0.0f;
    RTXDI_StorePackedGIReservoir(packed,layout,p,bank);
}
#endif

#if HY_GI_CANDIDATE_BUFFER
static uint hy_gi_donor_index;
static uint hy_gi_chosen_index;

RTXDI_GIReservoir hy_gi_load_donor(RTXDI_ReservoirBufferParameters layout,uint2 p,uint bank) {
    hy_gi_donor_index=RTXDI_ReservoirPositionToPointer(layout,p,bank);
    return RTXDI_UnpackGIReservoir(gi_records[hy_gi_donor_index]);
}

bool hy_gi_combine(inout RTXDI_GIReservoir reservoir,RTXDI_GIReservoir candidate,float random,float target) {
    bool selected=RTXDI_CombineGIReservoirs(reservoir,candidate,random,target);
    if(selected)hy_gi_chosen_index=hy_gi_donor_index;
    return selected;
}

// Keep only the winning record's index. The SDK still chooses and
// normalizes the reservoir using its own streaming algorithm.
#define RTXDI_LoadGIReservoir hy_gi_load_donor
#define RTXDI_CombineGIReservoirs hy_gi_combine
#include "Rtxdi/GI/SpatioTemporalResampling.hlsli"
#undef RTXDI_CombineGIReservoirs
#undef RTXDI_LoadGIReservoir
#endif

RTXDI_GIReservoir hy_gi_candidate(RAB_Surface receiver,uint seed,uint bounces,out uint2 endpoint) {
    endpoint=~0u;
    float2 u=hy_draw(seed);
    float3 d=hy_cone(receiver.shading,sqrt(1-u.y),u.x);
    float pdf=max(0,dot(receiver.shading,d))/HY_PI;
    TiHit hit;
    if(!(pdf>0) || dot(receiver.geometry,d)<=0 ||
       !hy_closest(receiver.position,d,receiver.identity,receiver.geometry,hit)) {
        // The cosine proposal was drawn, with zero contribution. RTXDI
        // uses the input M in bias correction (research credits, ReSTIR GI).
        // The dummy endpoint cannot be selected by a positive-weight draw.
        return RTXDI_MakeGIReservoir(receiver.position+d,-d,0,pdf);
    }
    float2 cone=ti_advance_cone(ti_camera_cone(receiver.position),hit.t,0,1);
    HySurface m=hy_decode(hit,-d,false,cone.x);
    endpoint=uint2(hit.obj,hit.prim);
    float3 position=hit.position,normal=m.g;
    float3 sum=0,beta=1;
    [loop]for(uint bounce=0u;bounce<bounces;++bounce){
        float3 albedo=hy_diffuse(m);
        if(m.live<=0 || m.transmit>0 || !any(albedo>0))break;
        float3 irradiance;
        hy_sample_light(m,hit.position,-d,uint2(hit.obj,hit.prim),seed,false,irradiance);
        sum+=beta*albedo*irradiance;
        if(bounce+1u==bounces)break;
        beta*=albedo*hy_matte_weight(m,saturate(dot(m.n,-d)));
#if HY_GI_CONTINUATION_ROULETTE || HY_ADAPTIVE_GI_CONTINUATION
        if(bounce==0u){
            // Weighted continuation preserves the conditional suffix mean
            // (PBRT 4e, Improving Efficiency; see the research credits).
            // The independent decision preserves surviving ray samples.
            float survival=1.f;
#if HY_GI_CONTINUATION_ROULETTE
            survival=clamp(max(beta.r,max(beta.g,beta.b)),0.5f,1.f);
#endif
#if HY_ADAPTIVE_GI_CONTINUATION
            // Use one decision and one weight even with throughput roulette.
            survival=min(survival,asfloat(gi_options.Load(24u)));
#endif
            uint roulette=hy_hash(seed^0x603f4f97u);
            if(hy_next(roulette)>=survival)break;
            beta*=rcp(survival);
        }
#endif
        u=hy_draw(seed);
        d=hy_cone(m.n,sqrt(1-u.y),u.x);
        TiHit next;
        if(dot(m.g,d)<=0 || !hy_closest(hit.position,d,uint2(hit.obj,hit.prim),m.g,next))break;
        hit=next;
        cone=ti_advance_cone(cone,hit.t,0,1);
        m=hy_decode(hit,-d,false,cone.x);
    }
    return RTXDI_MakeGIReservoir(position,normal,hy_clean(sum),pdf);
}

RTXDI_ReservoirBufferParameters hy_gi_layout(uint4 grid) {
    RTXDI_ReservoirBufferParameters layout=(RTXDI_ReservoirBufferParameters)0;
    layout.reservoirBlockRowPitch=grid.x;
    layout.reservoirArrayPitch=grid.y;
    return layout;
}

#if HY_GI_ONLY_CANDIDATE
void hy_gi_trace_candidate(uint2 p) {
    uint4 grid=gi_options.Load4(0u);
    RAB_Surface receiver=RAB_GetGBufferSurface(int2(p),false);
    RTXDI_GIReservoir candidate=RTXDI_EmptyGIReservoir();
    uint2 endpoint=~0u;
    if(RAB_IsSurfaceValid(receiver))
        candidate=hy_gi_candidate(receiver,hy_seed(p,0x8ca02747u),gi_options.Load(28u),endpoint);
    uint current=grid.z&1u;
    gi_positions[hy_plane(p,current)]=float4(receiver.position,receiver.depth);
    hy_gi_store(candidate,endpoint,hy_gi_layout(grid),p,current);
}
#else
void hy_restir_gi(uint2 p) {
    uint4 grid=gi_options.Load4(0u);
    uint4 quality=gi_options.Load4(16u);
    RTXDI_ReservoirBufferParameters layout=hy_gi_layout(grid);
    uint current=grid.z&1u;
    RTXDI_GIReservoir selected=RTXDI_EmptyGIReservoir();
    RAB_Surface receiver=RAB_GetGBufferSurface(int2(p),false);
    float4 output=0;
    uint2 endpoint=~0u;
    if(RAB_IsSurfaceValid(receiver)){
#if HY_GI_CANDIDATE_BUFFER
        // Each pixel reads only its own current candidate. All donors are
        // in the previous half of the same SDK reservoir allocation.
        uint index=RTXDI_ReservoirPositionToPointer(layout,p,current);
        RTXDI_PackedGIReservoir packed=gi_records[index];
        RTXDI_GIReservoir initial=RTXDI_UnpackGIReservoir(packed);
        endpoint=hy_gi_endpoint(packed);
        selected=initial;
        float3 motion=float3(TI_LOAD(receivers,hy_plane(p,2u)).xy,
                             hy_project(16u,receiver.position).w-receiver.depth);
        if(HY_HISTORY && grid.w!=0u && all(isfinite(motion)) && all(abs(motion.xy)<2.0f*float2(HY_SIZE))){
            RTXDI_RuntimeParameters runtime=(RTXDI_RuntimeParameters)0;
            runtime.neighborOffsetMask=7u;
            runtime.frameIndex=HY_FRAME;
            RTXDI_GISpatioTemporalResamplingParameters opts=(RTXDI_GISpatioTemporalResamplingParameters)0;
            opts.depthThreshold=0.02f;
            opts.normalThreshold=0.9f;
            opts.biasCorrectionMode=RTXDI_BIAS_CORRECTION_BASIC;
            opts.numSamples=quality.x;
            opts.samplingRadius=asfloat(quality.y);
            opts.maxHistoryLength=grid.w;
            opts.maxReservoirAge=grid.w;
            RTXDI_RandomSamplerState rng=RTXDI_CreateRandomSamplerFromDirectSeed(hy_seed(p,0xcb412693u),0u);
            hy_gi_donor_index=~0u;
            hy_gi_chosen_index=~0u;
            selected=RTXDI_GISpatioTemporalResampling(p,receiver,1u-current,motion,initial,rng,runtime,layout,opts);
            if(hy_gi_chosen_index!=~0u)endpoint=hy_gi_endpoint(gi_records[hy_gi_chosen_index]);
        }
#else
        selected=hy_gi_candidate(receiver,hy_seed(p,0x8ca02747u),quality.w,endpoint);
#endif
        if(RTXDI_IsValidGIReservoir(selected)){
            float3 delta=selected.position-receiver.position;
            float distance=length(delta);
            float cosine=hy_gi_cosine(receiver,hy_unit(delta,0));
            float visibility=cosine>0 && any(selected.radiance>0)?
                (selected.age==0u?1.0f:hy_gi_visibility(receiver,selected.position,selected.normal,endpoint)):0.0f;
            HySurface material=hy_load(gbuf,p);
            float3 v=hy_unit(HY_CAMERA-receiver.position,receiver.shading);
            float3 gi=selected.radiance*(cosine*visibility*selected.weightSum/HY_PI)*hy_matte_weight(material,dot(receiver.shading,v));
            output=float4(hy_clean(gi),distance);
        }
    }
#if HY_GI_CANDIDATE_BUFFER
    // Do not publish a positive sample when its true endpoint could not
    // be represented. Zero-value trials still count in SDK normalization.
    if((endpoint.x>=0xffffffu || endpoint.y>=0x1000000u) && any(selected.radiance>0))
        selected=RTXDI_EmptyGIReservoir();
    hy_gi_store(selected,endpoint,layout,p,current);
#else
    RTXDI_StoreGIReservoir(selected,layout,p,current);
    gi_positions[hy_plane(p,current)]=float4(receiver.position,receiver.depth);
#endif
    TI_STORE(p,output);
}
#endif
