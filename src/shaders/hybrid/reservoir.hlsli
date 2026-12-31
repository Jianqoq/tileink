// ReSTIR DI after Bitterli et al. (L1 in docs/native/research-credits.md).
// Each draw keeps a canonical light key and a unit-square sample. Its
// response includes the area-to-solid-angle change at its own receiver.
// Never reuse direction, visibility, or a PDF from a neighboring surface.
uint hy_reservoir_budget(){
    return settings.region.z>settings.options.w ? settings.features.x-settings.options.w : 0u;
}
float hy_class(HySurface m) {
    uint3 q=uint3(round(float3(m.rough,m.metal,m.transmit)*127.0f));
    return float((q.x|(q.y<<7u)|(q.z<<14u))+1u)*m.live;
}
struct HyPool {
    float3 selected;
    float target;
    float sum;
    float count;
};
void hy_offer(inout HyPool pool,float3 light,float target,float inverse,float count,float u) {
    if(!(count>0))return;
    pool.count+=count;
    float w=target*inverse*count;
    if(!(w>0) || !isfinite(w) || !isfinite(pool.sum+w))return;
    pool.sum+=w;
    if(u*pool.sum<w) {
        pool.selected=light;
        pool.target=target;
    }
}
float4 hy_finish(HyPool pool) {
    float w=pool.target>0?pool.sum/(pool.target*pool.count):0;
    return isfinite(w)&&w>0 ? float4(pool.selected,w):0;
}
// A sky draw needs the same discrete texel at every receiver. Store the
// two 14-bit coordinates in a negative normal float. Positive IDs remain
// one-based, zero is empty and yz still hold the original unit-square pair.
// No extra reservoir plane is needed. set_environment invalidates history.
float4 hy_propose(uint2 p,float3 pos,float3 normal,uint sampleIndex) {
    float4 draw;
    if(settings.options.w>0u){
        float weight;
        float u=ti_light_random(p,settings.layout_info.x,sampleIndex).x;
        uint key=hy_residual_light(u,weight);
        draw=float4(float(key+1u),ti_light_random(p,settings.layout_info.y,sampleIndex),weight);
    }else draw=ti_propose(p,pos,normal,sampleIndex);
#if !TI_FLAT_SKY
    uint key=uint(draw.x)-1u;
    if(TI_LOAD(emitters,ti_emitter_at(key,0)).w==6 && all(settings.sky_extent.xy<=16384u)) {
        uint2 cell=ti_sky_pick((draw.yz-0.5f)+0.5f);
        draw.x=hy_sky_key(cell);
    }
#endif
    return draw;
}
bool hy_valid_draw(float key) {
    return key!=0 && key<=float(settings.region.z);
}
TiEmitterRay hy_replay(float3 draw,float3 pos,bool estimate) {
#if !TI_FLAT_SKY
    if(draw.x<0) {
        uint bits=asuint(-draw.x)-0x3f800000u;
        uint2 cell=uint2(bits&16383u,bits>>14u);
        TiEmitterRay r=(TiEmitterRay)0;
        if(any(cell>=settings.sky_extent.xy))return r;
        r.endpoint=~0u;
        r.distance_to_light=3.402823466e38f;
        r.cone=1;
        ti_sky_at((draw.yz-0.5f)+0.5f,cell,r.direction,r.emission,r.density);
        return r;
    }
#endif
    uint key=uint(draw.x)-1u;
    uint kind=uint(TI_LOAD(emitters,ti_emitter_at(key,0)).w);
    return ti_light_ray(key,kind,pos,draw.yz-0.5f,true,estimate);
}
// Candidate scores must support the entire smooth front hemisphere.
// Only the selected connection pays for the curvature test (D85).
float hy_potential(HySurface m,float3 eye,TiEmitterRay r) {
    if(m.back==0 && m.transmit==0)m.g=m.n;
    return max(1e-8f,ti_luma(hy_evaluate(m,eye,r)));
}
float hy_target(HySurface m,float3 pos,float3 eye,float4 sample_data) {
    if(!hy_valid_draw(sample_data.x))return 0;
    TiEmitterRay r=hy_replay(sample_data.xyz,pos,true);
    // A light below this receiver's horizon can illuminate its neighbor.
    // Keep positive support for all canonical draws during resampling.
    // Only the final evaluated radiance, never this floor, reaches the film.
    return hy_potential(m,eye,r);
}
void hy_merge(inout HyPool pool,HySurface m,float3 pos,float3 eye,float4 draw,float count,inout uint seed) {
    float target=hy_target(m,pos,eye,draw);
    hy_offer(pool,draw.xyz,target,draw.w,count,hy_next(seed));
}
#if HY_INIT
groupshared float4 hy_draws[64];
#if HY_SAMPLES
groupshared float4 hy_directions[64];
groupshared float3 hy_emissions[64];
#endif
void hy_init(uint2 p){
    // Three or more lights use a receiver-independent global CDF. Every
    // lane sees distinct, uniformly shifted entries of the same pool.
    // The two-light distribution depends on position. Tail groups cannot
    // use a barrier because their missing lanes never enter this function.
    uint proposals=hy_reservoir_budget();
    bool blockProposals=proposals>0u && settings.region.z>=3u && proposals<=8u && all((p&~7u)+7u<HY_SIZE);
    uint lane=(p.x&7u)+8u*(p.y&7u);
    if(blockProposals) {
#if HY_SAMPLES
        uint2 q=hy_sample_coord(hy_hash((p.x>>3u)+(p.y>>3u)*HY_SIZE.x));
        // Permute the 64 CDF strata before sharing them. An odd stride
        // preserves the permutation and separates adjacent candidates.
        q.x=(q.x&~63u)+((lane*17u)&63u);
        float4 first=TI_LOAD(hy_proposals,q);
        hy_draws[lane]=first;
        if(first.x<0) {
            hy_directions[lane]=TI_LOAD(hy_proposals,q+uint2(0,HY_POOL_SIDE));
            hy_emissions[lane]=TI_LOAD(hy_proposals,q+uint2(0,2u*HY_POOL_SIDE)).xyz;
        }
#else
        hy_draws[lane]=hy_propose(p,0,0,0u);
#endif
        GroupMemoryBarrierWithGroupSync();
    }
    HyPool pool=(HyPool)0;
    uint seed=hy_seed(p,0xf1e4b7u);
    bool relit;
    HySurface m=hy_gbuffer(p,relit);
    float prevCount=0;
    if(m.live>0 && proposals>0u) {
        float3 pos=TI_LOAD(receivers,hy_plane(p,3)).xyz;
        float3 eye=normalize(HY_CAMERA-pos);
        [loop]for(uint i=0;i<proposals;i++) {
            float4 draw;
#if HY_SAMPLES
            // XOR within a 2x2 (then 4x2) footprint. Every lane gets
            // distinct draws for up to eight candidates, even on edges.
            uint slot=lane^((i&1u)|((i&2u)<<2u)|((i&4u)>>1u));
#else
            uint slot=(lane+i*17u)&63u;
#endif
            if(blockProposals)draw=hy_draws[slot];
            else draw=hy_propose(p,pos,m.n,i);
#if HY_SAMPLES
            if(blockProposals && draw.x<0) {
                TiEmitterRay r=hy_sample_sky(hy_directions[slot],hy_emissions[slot]);
                float target=hy_potential(m,eye,r);
                hy_offer(pool,draw.xyz,target,draw.w,1,hy_next(seed));
                continue;
            }
#endif
            hy_merge(pool,m,pos,eye,draw,1,seed);
        }
        float2 prevPixel=float2(p)+TI_LOAD(receivers,hy_plane(p,2)).xy;
        if(HY_RESERVOIR_HISTORY && !relit && settings.features.y>0u && hy_inside(prevPixel)) {
            uint2 at=uint2(floor(prevPixel+0.5f));
            HySurface old=hy_load(previous_g,at);
            float expected=hy_project(16u,pos).w;
            // Conservative rejection at disocclusions and motion-ID changes.
            if(m.slot==old.slot && old.row==m.row && old.live>0 && dot(m.n,old.n)>0.94f &&
                abs(m.rough-old.rough)<0.08f && expected>0 &&
                abs(old.depth-expected)<max(0.001f,0.02f*expected)) {
                float4 prior=TI_LOAD(previous_di,at);
                float4 meta=TI_LOAD(previous_di,hy_plane(at,1));
                prevCount=clamp(meta.x,0,float(proposals*settings.features.y));
#if HY_SAMPLES
                // The prior score has positive support. As for spatial reuse,
                // use the same score in selection and normalization, then
                // evaluate the chosen light and its visibility at this hit.
                hy_offer(pool,prior.xyz,meta.z,prior.w,prevCount,hy_next(seed));
#else
                hy_merge(pool,m,pos,eye,prior,prevCount,seed);
#endif
            }
        }
    }
    feedback_out[p]=hy_finish(pool);
    feedback_out[hy_plane(p,1)]=float4(pool.count,prevCount,pool.target,hy_class(m));
}
#endif
#if HY_DIRECT
float4 hy_spatial(uint2 p,HySurface m,out float3 stats) {
    HyPool pool=(HyPool)0;
    uint seed=hy_seed(p,0xf4c6a2u);
    float4 meta=TI_LOAD(current_di,hy_plane(p,1));
    stats=float3(float(meta.x>0),meta.y,0);
    if(settings.features.z==0u || asfloat(TI_RAW(0u).y)<=0)return TI_LOAD(current_di,p);
    float neighbors=0;
    if(meta.x>0) {
        float4 own=TI_LOAD(current_di,p);
        hy_offer(pool,own.xyz,meta.z,own.w,meta.x,hy_next(seed));
        float radius=asfloat(TI_RAW(0u).y);
#if HY_SAMPLES
        // A common rotation makes neighboring fetches contiguous. Each
        // pixel keeps its own center, reservoir tests and selection RNG.
        uint rotation=hy_seed(p>>3u,0xbc793abu);
        float phi=hy_next(rotation);
        seed+=0x9e3779b9u;
#else
        float phi=hy_next(seed);
#endif
        [loop]for(uint i=0;i<settings.features.z && radius>0;i++) {
            float s,c;
            sincos((phi+float(i)*0.618033989f)*2*HY_PI,s,c);
            int2 q=int2(p)+int2(round(float2(s,c)*radius*sqrt((i+0.5f)/settings.features.z)));
            if(any(q<0)||any(q>=int2(HY_SIZE))||all(q==int2(p)))continue;
            float4 other=TI_LOAD(current_di,hy_plane(uint2(q),1));
            float4 guide=TI_LOAD(gbuf,uint2(q));
            if(other.w<=0 || abs(guide.w-m.depth)>max(0.001f,m.depth*0.02f) ||
                dot(m.n,guide.xyz)<0.94f)continue;
            [branch]if(other.w!=meta.w) {
                HySurface near=hy_load(gbuf,uint2(q));
                if(abs(m.rough-near.rough)>0.1f || abs(near.metal-m.metal)>0.1f || abs(near.transmit-m.transmit)>0.1f)continue;
            }
            float count=other.x;
            float4 offer=TI_LOAD(current_di,q);
            // Reuse the proposal's score only to choose the reservoir.
            // hy_finish divides by this same score, so it cancels out of
            // the estimator. Evaluate radiance and visibility at p below.
            hy_offer(pool,offer.xyz,other.z,offer.w,count,hy_next(seed));
            neighbors+=1;
        }
    }
    stats.z=neighbors;
    return hy_finish(pool);
}
#endif
#if HY_DIRECT
#if HY_LOCAL_SAMPLES
float4 hy_local_connections(uint2 p,HySurface m,float3 pos,float3 eye,uint2 id) {
    // Permute columns within each of the eight equal-probability rows.
    // Odd strides visit all columns.
    uint phase=(p.x+3u*p.y+5u*TI_RAW(hy_local_table()).y)&7u;
    float3 sum=0;
    float active=0;
    uint count=hy_local_count();
    [loop]for(uint j=0u;j<count;++j) {
        float w=hy_local_weight(pos,j);
        if(w<=0)continue;
        active=1;
        uint4 group=hy_local_key(j);
        [loop]for(uint i=0u;i<HY_LOCAL_SAMPLES;++i) {
            uint2 at=uint2((phase+3u*i)&7u,j*8u+i);
            float4 draw=TI_LOAD(hy_strata,at+uint2(16,0));
            if(!(draw.w>0) || !any(draw.xyz>0))continue;
            float4 spot=TI_LOAD(hy_strata,at);
            float3 normal=TI_LOAD(hy_strata,at+uint2(8,0)).xyz;
            float3 d=spot.xyz-pos;
            float d2=dot(d,d);
            if(!(d2>0))continue;
            TiEmitterRay r=(TiEmitterRay)0;
            r.distance_to_light=sqrt(d2);
            r.direction=d/r.distance_to_light;
            r.endpoint=uint2(group.x,uint(spot.w));
            float projection=dot(normal,-r.direction);
            if(group.w==5u)projection=abs(projection);
            if(projection<=0)continue;
            float3 flux=hy_response(m,eye,r.direction)*draw.xyz;
            if(any(flux>0))sum+=flux*(w*draw.w/HY_LOCAL_SAMPLES*projection/d2)*hy_visible(pos,m.g,id,r);
        }
    }
    // Zero radiance with valid support is an actual shadow.
    return float4(hy_clean(sum/hy_local_scale(m)),active);
}
#endif
void hy_direct(uint2 p) {
#if HY_LOCAL_SAMPLES
    float4 extra=0;
#endif
    HySurface m=hy_load(gbuf,p);
    float3 rgb=0;
#ifdef HY_DIRECT_SPECULAR_PLANE
    float4 sampled_specular=float4(0,0,0,HY_INF);
    bool filter_specular=hy_filter_direct_specular(m);
#endif
    float3 diffuse=0;
    float distance=HY_INF;
    float3 key=0;
    float3 stats=0;
    HyShadow shadow;
    shadow.visible=1; shadow.distance=0;
    if(m.live>0) {
        float3 pos=TI_LOAD(receivers,hy_plane(p,3)).xyz;
        float3 eye=normalize(HY_CAMERA-pos);
        float4 face=TI_LOAD(receivers,hy_plane(p,1));
        uint2 id=uint2(face.xy);
        if(any(HY_RADIANCE>0)) {
            uint seed=hy_seed(p,0xfd42a31u);
            float3 d=hy_sun_direction(hy_draw(seed));
            HySurface curved=m;
            float3 shift=hy_terminator(curved,id,face.zw,d);
            key=hy_response(curved,eye,d,!hy_delta(m) || HY_SUN.w>0)*HY_RADIANCE;
            if(any(key>0))shadow=hy_shadow(pos+shift,d,id,curved.g);
        }
#if HY_LOCAL_SAMPLES
        // A receiver outside the traced specular range gets both lobes
        // from explicit light connections. Its small-light contribution
        // can use the same quadrature even without a shared probe ray.
        bool untraced=HY_FILTER_DIFFUSE && !hy_trace_specular(m) &&
                      m.transmit==0 && any(hy_diffuse(m)>0);
        bool separate=hy_local_receiver(m) || untraced;

#endif
        float4 sample_data=hy_spatial(p,m,stats);
        if(sample_data.w>0 && hy_valid_draw(sample_data.x)) {
            TiEmitterRay r=hy_replay(sample_data.xyz,pos,false);
#if HY_LOCAL_SAMPLES
            if(separate && r.endpoint.x!=~0u)r.emission*=hy_residual(r.endpoint.x,pos);
#endif
            float3 light;
            HySurface curved=m;
            float3 shift=hy_terminator(curved,id,face.zw,r.direction);
            float3 glossy=hy_emitter_lobes(curved,eye,r,false,light);
            float3 albedo=hy_diffuse(m);
            float3 c=glossy+albedo*light;
            // Only the final reservoir connection queries visibility.
            if(any(c>0)) {
                TiEmitterRay segment=hy_moved_segment(r,shift);
                HyShadow connection;
                if((HY_FILTER_DIFFUSE && any(albedo>0))
#ifdef HY_DIRECT_SPECULAR_PLANE
                   || filter_specular
#endif
                ) {
                    connection=hy_shadow(pos+shift,segment.direction,id,curved.g,
                                         segment.distance_to_light,segment.endpoint);
                }else{
                    connection.visible=hy_visible(pos+shift,curved.g,id,segment);
                    connection.distance=HY_INF;
                }
                float weight=sample_data.w*connection.visible;
                // Evaluate at unit diffuse reflectance. Even a zero channel in
                // a colored texture must not contaminate its neighbors.
                if(HY_FILTER_DIFFUSE && any(albedo>0)) {
                    c=glossy;
                    diffuse=light*weight;
                    // D113. Diffuse NRD needs a near-zero distance at contact
                    // (NRD 4.18). An occluded sample ends at the blocker.
                    distance=min(r.distance_to_light,connection.distance);
                }
#ifdef HY_DIRECT_SPECULAR_PLANE
                if(filter_specular) {
                    // NRD 4.18 requires radiance and a matching visibility
                    // distance. Exact lights and the sun keep their own route.
                    sampled_specular=float4(hy_clean(glossy*weight),min(r.distance_to_light,connection.distance));
                    c-=glossy;
                }
#endif
                rgb=c*weight;
            }
        }
#if HY_LOCAL_SAMPLES
        if(separate)extra=hy_local_connections(p,m,pos,eye,id);
#endif
        rgb+=hy_exact_lights(m,pos,eye,id,false,face.zw);
    } else if(m.depth<=0) {
        float2 xy=(float2(p)+0.5f)/float2(HY_SIZE)*float2(2,-2)+float2(-1,1);
        float4 z=ti_unproject(float4(xy,1,0));
        rgb=hy_sky(normalize(z.xyz-HY_CAMERA*z.w));
    }
    if(TI_RAW(0u).z==10u) rgb=float3(stats.y/max(1,hy_reservoir_budget()*settings.features.y),stats.z/max(1,settings.features.z),stats.x>0?0.25f:0);
#if HY_PACK_SIGNAL
    hy_penumbra(p,shadow.distance,shadow.visible);
#endif
#if HY_LOCAL_SAMPLES
    if(any(HY_RADIANCE>0))TI_STORE(hy_plane(p,3u),extra);
    else {key=extra.xyz;shadow.distance=extra.w;}
#endif
    TI_STORE(p,float4(hy_clean(rgb),shadow.visible));
#ifdef HY_DIRECT_SPECULAR_PLANE
    TI_STORE(hy_plane(p,HY_DIRECT_SPECULAR_PLANE),sampled_specular);
#endif
    TI_STORE(hy_plane(p,1),float4(hy_clean(key),shadow.distance));
    if(HY_FILTER_DIFFUSE)TI_STORE(hy_plane(p,2),float4(hy_clean(diffuse),distance));
}
#endif
