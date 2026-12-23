// Map the original NEE endpoint into the new receiver's measure. BSDF
// MIS and the position-dependent light mass still belong to that receiver.
// Never re-walk a random light-selection branch or resample the sky.
TiConnection ti_pt_reconnect_light(TiPtLink a,TiHit h,uint2 src,uint depth,uint frame,float3 axis){
    TiConnection c=(TiConnection)0;
    bool sky_sample=a.depth==ti_pt_infinity;
    uint key=sky_sample?settings.region.z-1u:a.face.x;
    if(key>=settings.region.z)return c;
    c.key=key;
    c.mass=ti_source_mass(key,h.position,axis);
    if(!(c.mass>0))return c;
    if(sky_sample){
        c.ray.direction=ti_pt_dir(a);
        c.ray.emission=ti_environment(c.ray.direction);
        c.ray.density=ti_sky_mixture(c.ray.direction,axis,ti_sky_density(c.ray.direction));
        if(!(c.ray.density>0))return c;
        c.ray.endpoint=uint2(~0u,~0u);
        c.ray.distance_to_light=3.402823466e38f;
        c.ray.cone=1;
    }else{
#if TI_DISTANT
        c.ray=ti_light_ray(key,0u,h.position,0);
#else
        uint kind=uint(TI_LOAD(emitters,ti_emitter_at(key,0)).w);
        float2 uv=ti_path_sample_at(src,settings.layout_info.y,depth,0u,frame);
        c.ray=ti_light_ray(key,kind,h.position,uv-0.5f);
#endif
    }
#if TI_CONNECTION_PROFILE
    c.id=uint(TI_LOAD(emitters,ti_emitter_at(key,4)).x);
#endif
    if(c.ray.distance_to_light>0 && c.ray.cone>0 && any(c.ray.emission>0))
        c.weight=rcp(c.mass);
    return c;
}

bool ti_pt_has_face(uint2 face){
    if(face.x>=TI_RAW(18).z)return false;
    return face.y<uint(ti_table(objects,1u+5u*face.x).y);
}

// Shift only the selected path. Reconstruct its first receiver from the
// actual camera hit. All connections use current geometry and visibility,
// including moving alpha masks. Random replay uses the source pixel AND
// frame at every depth. It neither replays roulette nor traces any of
// the unselected shadow rays.
struct TiPtShift {
    TiPtColor value;
    float jacobian;
    TiPtLink link;
};

TiPtShift ti_pt_shift(TiPtDraw r,TiPtSurface to){
    TiPtShift outv=(TiPtShift)0;
    if(!(r.target>0))return outv;
    uint2 src=uint2(r.source%settings.region.x,r.source/settings.region.x);
    uint depth=r.event>>1u;
    bool escape=(r.event&1u)!=0;
    TiHit h=(TiHit)0;
    h.obj=to.face.x;
    h.prim=to.face.y;
    h.uv=to.uv;
    h.position=to.position;
    h.normal=to.normal;
    h.t=length(h.position-asfloat(TI_RAW(2u)).xyz);
    float3 view=to.view;
    float3 beta=1,share=0;
    TiPtEdge incoming=(TiPtEdge)0;
    float2 cone=0;
    TiFootprint footprint=(TiFootprint)0;
#if (!TI_STANDARD || !TI_NO_MAPS) && !TI_LINEAR_REPEAT
    footprint=ti_camera_frame(h.position,view,h.normal);
    cone=ti_camera_cone(h.position);
#endif
    uint last=depth;
#if !TI_TERMINAL_VISIBILITY
    bool registered=false;
    if(escape)last++;
#endif
    [loop]for(uint b=0;b<=last;b++){
        float3 dn[2],departure;
        float4 m[16],uv;
        if(!ti_path_material(h,view,cone.x,footprint,dn,m,uv,departure,true))return outv;
#if !TI_TERMINAL_VISIBILITY
        if(b>depth){
            if(TI_RAW(3).z==0u)
                outv.link=ti_pt_link(outv.link,to,h,incoming,0.159154943f,departure,view,b);
            if(!registered)outv.value.rgb+=beta*m[2].rgb*m[2].w;
            if((uint(m[1].w)&2u)!=0u)outv.value.rgb+=beta*m[0].rgb;
            break;
        }
#endif
        float3 anchor_plane=departure;
#if !TI_ROUGH_BASE && !TI_DISTANT_PATH
        departure=0;
#endif
#if !TI_DISTANT_PATH
        if((uint(m[1].w)&2u)!=0u)return outv;
#endif
#if TI_SURFACE_ONLY
        m[8].w=0;
#endif
        TiInterface boundary=ti_surface_boundary(ti_media(asfloat(TI_RAW(1).x)),h.obj,m[14].z>0,max(1.0f,m[3].z),m[8].w>0,m[1].w);
        if(boundary.op!=0u)return outv;
        TiLobes l=ti_material_lobes(m,h.normal,view,boundary);
        uint2 face=uint2(h.obj,h.prim);
        float3 matte;
        // Past a surface pivot we replay the source dimensions.
        // Otherwise the terminal light is the stored pivot itself.
        bool nee=b==depth && !escape;
        float sky_mass=0;
#if TI_DAYLIGHT
        // Match the primary proposal even when the donor was opaque.
        // Sunlight itself is paid locally on a split sheet. Its BSDF
        // continuation uses a sky mixture with no competing light draw.
        bool sheet=b==0u && (l.glass>0 || m[10].w>0) && sqrt(sqrt(l.alpha.x*l.alpha.y))>=0.3f &&
            any(saturate(m[0].rgb)*(1-saturate(m[1].x))*(1-saturate(m[8].z))>0);
        if(sheet && nee)return outv;
        if(sheet)sky_mass=-1;
#endif
#if TI_DECODED_AXIS
        float3 receiver=(TI_RAW(17).x!=0u && (l.glass>0 || m[10].w>0))?0:h.normal;
#else
        float3 receiver=ti_proposal_axis(h,false);
#endif
        TiConnection c=(TiConnection)0;
        TiScatter x=(TiScatter)0;
        bool distant=b==depth && escape && r.link.depth==ti_pt_infinity;
        bool connect=r.link.depth==b+1u;
        TiHit anchor=(TiHit)0;
        if(nee){
            if(r.link.depth>=ti_pt_infinity)
                c=ti_pt_reconnect_light(r.link,h,src,b,r.frame,receiver);
            else
                c=ti_propose_at(h,false,l.glass>0||m[10].w>0,src,b,0u,false,false,r.frame);
            if(!(c.weight>0))return outv;
            x.dir=c.ray.direction;
        }else if(distant){
            x.dir=ti_pt_dir(r.link);
            x.through=uint(dot(h.normal,x.dir)<0);
        }else if(connect){
            if(!ti_pt_has_face(r.link.face))return outv;
            anchor.obj=r.link.face.x;
            anchor.prim=r.link.face.y;
            anchor.uv=r.link.uv;
            if(!(ti_coverage(anchor.obj,anchor.prim,anchor.uv,true)>0))return outv;
            ti_resolve_geometry(anchor,0,true);
            float3 delta=anchor.position-h.position;
            anchor.t=length(delta);
            if(!(anchor.t>0 && min(l.alpha.x,l.alpha.y)>=0.04f))return outv;
            x.dir=delta/anchor.t;
            if(dot(anchor.normal,x.dir)>0)anchor.normal=-anchor.normal;
            x.through=uint(dot(h.normal,x.dir)<0);
            x.spread=1;
        }else{
            float2 u=ti_path_sample_at(src,asuint(settings.gates.y),b,0u,r.frame);
            float2 choice=ti_path_sample_at(src,asuint(settings.gates.x),b,0u,r.frame);
            x=ti_sample_bsdf(l,h.normal,view,u,choice);
#if TI_DAYLIGHT
            if(sheet)ti_sheet_scatter(x,l,view,h.normal,ti_path_sample_at(src,settings.layout_info.y,0,0,r.frame));
#endif
#if TI_TERMINAL_VISIBILITY
            if(escape && b==depth && r.link.depth==0u && x.delta==0u)return outv;
#endif
        }
        if(nee || distant || connect){
#if TI_DISTANT_PATH && TI_ROUGH_BASE
            if(!ti_lit_side(h.normal,l.n,x.dir,m[10].w))return outv;
#endif
            x.pdf=ti_bsdf_pdf(l,view,x.dir,h.normal);
        }
#if TI_DAYLIGHT
        if(sheet && (distant || connect)){
            x.pdf=(1-ti_sheet_sky_mass)*x.pdf+ti_sheet_sky_mass*ti_sky_density(x.dir);
        }
#endif
        // The reverse shift must choose the very same vertex. Reject
        // both an earlier valid connection and a newly invalid pivot.
        outv.link=ti_pt_link(outv.link,to,h,incoming,x.delta==0u?x.pdf:-1,anchor_plane,view,b);
        if(nee)outv.link=ti_pt_light(outv.link,c);
        if(distant)outv.link=ti_pt_escape(outv.link,x.dir,x.pdf,false);
        if((outv.link.depth!=0u && outv.link.depth!=r.link.depth) ||
           (r.link.depth==b && b!=0u && outv.link.depth==0u))return (TiPtShift)0;
        float3 response=ti_response(m,l,h.normal,view,x.dir,x.delta!=0u,matte);
        if(!any(response>0))return outv;
        if(b==0u)share=saturate(matte/max(1e-30f,response));
        if(!nee && !(x.pdf>0))return outv;
        incoming=ti_pt_edge(h.normal,l,x);
        float3 origin=ti_scatter_origin(h,x.through!=0u,m[8].w>0,view,false);
#if TI_TERMINAL_VISIBILITY
        if(b==depth || connect){
#else
        if(nee || connect){
#endif
            // All three cases require only a visibility segment.
            float distance=nee?c.ray.distance_to_light:(connect?anchor.t:3.402823466e38f);
            uint mask=nee?settings.layout_info.z:255u;
            uint2 endpoint=nee?c.ray.endpoint:(connect?r.link.face:uint2(~0u,~0u));
            float visible=1;
            if(mask!=0u)visible=ti_transmittance(nee?h.position:origin,x.dir,0,distance,face,endpoint,mask,departure,!nee);
            if(!(visible>0))return outv;
            if(nee){
                c.weight*=visible;
                outv.value.rgb=beta*ti_incident(c,x.pdf,(TiVolume)0)*response;
                break;
            }
            if(b==depth){
                if(TI_RAW(0).x==0u)return outv;
                beta*=response/x.pdf;
                outv.value.rgb=ti_sky_miss(beta,x.dir,x.delta!=0u,x.pdf,h.position,receiver,sky_mass);
                break;
            }
        }
        beta*=response/x.pdf;
        TiHit target=anchor;
        bool found=connect;
        if(!connect)found=ti_trace_from(origin,x.dir,0,3.402823466e38f,255u,face,~0u,target,departure);
#if !TI_TERMINAL_VISIBILITY
        if(b==depth){
            float3 axis=receiver;
#if !TI_AREA_ONLY
            outv.value.rgb=beta*ti_panels(h.position,axis,x.dir,found?target.t:3.402823466e38f,
                                         x.pdf,x.delta!=0u,(TiVolume)0);
#endif
            if(!found){
                if(TI_RAW(0).x!=0u)
                    outv.value.rgb+=ti_sky_miss(beta,x.dir,x.delta!=0u,x.pdf,h.position,axis,sky_mass);
                break;
            }
            outv.value.rgb+=beta*ti_mesh_emission(target,x.dir,x.pdf,x.delta!=0u,h.position,axis,registered);
        }
#endif
        if(!found)return outv;
#if !TI_RESOLVE_AT_MATERIAL
        ti_resolve_geometry(target,x.dir,true);
#endif
#if (!TI_STANDARD || !TI_NO_MAPS) && !TI_LINEAR_REPEAT
        float eta=x.through!=0u && l.thin==0u?l.eta:1;
        cone=ti_advance_cone(cone,target.t,x.spread,eta);
#if TI_ROUGH_BASE
        footprint=(TiFootprint)0;
#else
        footprint=ti_scattered_frame(footprint,view,l,dn,x,target);
#endif
#endif
        h=target;
        view=-x.dir;
    }
    if(outv.link.depth!=r.link.depth)return (TiPtShift)0;
    outv.value.diffuse=outv.value.rgb*share;
    outv.jacobian=r.link.density>0?outv.link.density/r.link.density:1;
    if(!all(isfinite(outv.value.rgb)) || !isfinite(outv.jacobian))return (TiPtShift)0;
    return outv;
}

uint2 ti_pt_pack_axis(float3 d,uint mask){
    float2 q=d.xy/max(1e-25f,dot(abs(d),1.0f));
    if(d.z<0)q=(1-abs(q.yx))*float2(q.x<0?-1:1,q.y<0?-1:1);
    return uint2(round(saturate(0.5f*q+0.5f)*float(mask)));
}
float3 ti_pt_unpack_axis(uint2 code,uint mask){
    float2 f=float2(code)*(2.0f/float(mask))-1;
    float3 v=float3(f,1-abs(f.x)-abs(f.y));
    float t=saturate(-v.z);
    v.xy+=float2(v.x>=0?-t:t,v.y>=0?-t:t);
    return normalize(v);
}

#if TI_PT_TEMPORAL
void ti_pt_store(uint2 p,TiPtSurface s,TiPtDraw r){
    uint i=ti_pt_index(p),a=64u*i;
    uint2 v=ti_pt_pack_axis(s.view,65535u),n=ti_pt_pack_axis(s.normal,255u);
    uint2 uv=uint2(round(saturate(s.uv)*65535.f));
    uint meta=r.event|(uint(round(r.confidence))<<8u)|(n.x<<16u)|(n.y<<24u);
    // 64 bytes per pixel and 32-bit buffer offsets leave six high
    // bits in source. No new storage for the reconnection vertex.
    pt_output.Store4(a,uint4(r.source|(r.link.depth<<26u),r.frame,asuint(r.target),asuint(r.mass)));
    uint2 pivot=uint2(round(saturate(r.link.uv)*65535.f));
    uint3 chart=r.link.depth==ti_pt_infinity?asuint(ti_pt_dir(r.link)):uint3(r.link.face,pivot.x|(pivot.y<<16u));
    pt_output.Store4(a+16u,uint4(chart,asuint(r.link.density)));
    pt_output.Store4(a+32u,uint4(s.face,uv.x|(uv.y<<16u),v.x|(v.y<<16u)));
    pt_output.Store4(a+48u,uint4(asuint(s.position),meta));
}

// Reproject the previous foreground triangle into this frame. Its
// inverse motion follows the exposed boundary (Zeng et al., 2021).
// The RR surface and reflection guides stay in their own domains.
bool ti_pt_occluder(uint4 hit,uint2 prev,out float2 offset){
    offset=0;
    if(!ti_pt_has_face(hit.xy))return false;
    TiHit h=(TiHit)0;
    h.obj=hit.x;
    h.prim=hit.y;
    h.uv=float2(hit.z&65535u,hit.z>>16u)/65535.f;
    ti_resolve_geometry(h,0,true);
    uint table=TI_RAW(18).w;
    float4 x=float4(h.position,1);
    float w=dot(asfloat(TI_RAW(11)),x);
    if(!(w>0))return false;
    float2 clip=float2(dot(asfloat(TI_RAW(table)),x),dot(asfloat(TI_RAW(table+1u)),x));
    offset=float2(prev)+0.5f-(clip/w*float2(0.5f,-0.5f)+0.5f)*settings.region.xy;
    return all(isfinite(offset));
}

bool ti_pt_in_view(float2 q){
    return all(q>=0) && all(q<float2(settings.region.xy));
}

TiPtSurface ti_pt_previous(uint address){
    uint4 hit=pt_prior.Load4(address+32u);
    uint4 data=pt_prior.Load4(address+48u);
    float3 normal=ti_pt_unpack_axis(uint2(data.w>>16u,data.w>>24u)&255u,255u);
    TiPtSurface prior_surface;
    prior_surface.face=hit.xy;
    prior_surface.normal=normal;
    prior_surface.uv=float2(hit.z&65535u,hit.z>>16u)/65535.f;
    prior_surface.view=ti_pt_unpack_axis(uint2(hit.w&65535u,hit.w>>16u),65535u);
    prior_surface.position=asfloat(data.xyz);
    return prior_surface;
}
bool ti_pt_history(uint2 p,TiSignals g,out uint address,out TiPtDraw r){
    address=0;
    r=(TiPtDraw)0;
    if(TI_RAW(18).x==0u || g.pt.draw.confidence<=0)return false;
    TiPtSurface s=g.pt.surface;
    float2 center=float2(p)+0.5f;
#if TI_FILTER_OUTPUT && TI_TRACE_CAMERA
    float3 expected=g.pt.prior_position;
    float2 offset=g.screen.xy;
#else
    TiHit h=(TiHit)0;
    h.obj=s.face.x;
    h.prim=s.face.y;
    h.uv=s.uv;
    h.position=s.position;
    float3 expected;
    float2 offset=ti_surface_motion(p,h,expected);
#endif
    float2 q=center+offset;
    bool alternate=!ti_pt_in_view(q);
    if(alternate)q=center-offset;
    if(!ti_pt_in_view(q))return false;
    uint2 prev=uint2(q);
    uint a=ti_pt_index(prev)*64u;
    uint4 data=pt_prior.Load4(a+48u);
    uint4 hit=pt_prior.Load4(a+32u);
    float diameter=max(1e-5f,ti_camera_cone(s.position).x);
    float margin=TI_RAW(6u).y!=0u?0.1f*distance(s.position,asfloat(TI_RAW(2u)).xyz):3.f*diameter;
    if((data.w&0xff00u)!=0u && dot(asfloat(data.xyz)-expected,s.view)>margin){
        alternate=true;
        float2 correction;
        if(!ti_pt_occluder(hit,prev,correction))return false;
        q=center+correction;
        if(!ti_pt_in_view(q))return false;
        a=ti_pt_index(uint2(q))*64u;
        data=pt_prior.Load4(a+48u);
        hit=pt_prior.Load4(a+32u);
    }
    if((data.w&0xff00u)==0u)return false;
    float3 normal=ti_pt_unpack_axis(uint2(data.w>>16u,data.w>>24u)&255u,255u);
    // A temporal reservoir is a proposal, not a cached color. Match
    // geometry, then shift both ways at the actual two triangle charts.
    // Requiring identical primitive IDs discards most subpixel surfaces.
    if(dot(s.normal,normal)<0.9f)return false;
    float3 delta=asfloat(data.xyz)-expected;
    // A disocclusion candidate follows the occluder's motion and can
    // be many pixels along the background. Check both tangent planes.
    float gap=alternate?max(abs(dot(delta,normal)),abs(dot(delta,s.normal))):length(delta);
    if(gap>2*diameter)return false;
    if(any(hit.xy!=s.face) && !ti_pt_has_face(hit.xy))return false;
    address=a;
    uint4 desc=pt_prior.Load4(a);
    r.source=desc.x&0x03ffffffu;
    r.link.depth=desc.x>>26u;
    r.frame=desc.y;
    r.target=asfloat(desc.z);
    r.mass=asfloat(desc.w);
    uint4 pivot=pt_prior.Load4(a+16u);
    r.link.face=pivot.xy;
    r.link.uv=float2(pivot.z&65535u,pivot.z>>16u)/65535.f;
    r.link.density=asfloat(pivot.w);
    r.event=data.w&255u;
    if(r.link.depth==ti_pt_infinity)r.link.uv=asfloat(pivot.yz);
#if TI_PT_UNIT_CONFIDENCE
    r.confidence=1;
#else
    r.confidence=min(float((data.w>>8u)&255u),float(TI_RAW(18).y));
#endif
    return true;
}
#endif

// Pairwise MIS over the original draw, a reciprocal neighbor and the
// reprojected path. The original estimator contributes its full RGB in
// the unpaired term. Only the path selection for history is stochastic.
// Sum the eligible RGB proposals. Draw exactly one path for the next
// frame from their scalar masses after all MIS weights are known.
float ti_pt_keep(float target,float reverse,float C){
    return reverse>0?target/(target+C*reverse):1;
}
float ti_pt_weight(TiPtDraw d,float shifted,float J,float C){
    float den=C*d.target+shifted*J;
    return den>0?d.mass*J*d.confidence*C/den:0;
}
#if TI_PT_SPATIAL
groupshared TiPtDraw ti_pt_draws[64];
groupshared float3 ti_pt_pos[64];
groupshared float ti_pt_cross[64];
#endif
float3 ti_pt_exchange(uint2 p,inout TiSignals g,float3 rgb,bool valid,uint2 pair){
    TiPtState s=g.pt;
    if(!valid || !all(isfinite(rgb)))s=(TiPtState)0;
    TiPtColor estimate;
#if TI_DISTANT_PATH
    estimate.rgb=rgb;
    estimate.diffuse=g.diffuse;
#else
    estimate=s.paid;
#endif
    uint previous=0;
    TiPtDraw t=(TiPtDraw)0,v=(TiPtDraw)0;
    bool temporal=false,spatial=false;
    float reverse_t=0,reverse_s=0;
    TiPtShift from_t=(TiPtShift)0,from_s=(TiPtShift)0;
#if TI_PT_TEMPORAL
    temporal=ti_pt_history(p,g,previous,t) && s.draw.confidence>0;
#endif
#if TI_PT_SPATIAL
    uint lane=pair.x,peer=pair.y;
    ti_pt_draws[lane]=s.draw;
    ti_pt_pos[lane]=s.surface.position;
    GroupMemoryBarrierWithGroupSync();
    v=ti_pt_draws[peer];
    float3 other=ti_pt_pos[peer];
    float span=max(ti_camera_cone(s.surface.position).x,ti_camera_cone(other).x);
    spatial=peer!=lane && v.confidence>0 && s.draw.confidence>0 &&
            distance(s.surface.position,other)<=max(1e-5f,64.f*span);
#endif
    // Three possible shifts. Put long random walks first, drop empty
    // reservoirs before entering the loop. No MIS term is discarded.
    uint jobs=(temporal && s.draw.target>0?1u:0u)|
              (temporal && t.target>0?2u:0u)|(spatial && v.target>0?4u:0u);
#if TI_PT_SHUFFLE
    uint result_lane;
    uint src_lane=ti_pt_assign(jobs,result_lane);
    TiPtDraw inv_draw=ti_pt_inverse(s.draw,src_lane);
    previous=WaveReadLaneAt(previous,src_lane);
#else
    TiPtDraw inv_draw=s.draw;
#endif
    uint deep=(inv_draw.event>1u?1u:0u)|(t.event>1u?2u:0u)|(v.event>1u?4u:0u);
    jobs=(jobs&deep)|((jobs&~deep)<<4u);
    [loop]while(jobs!=0u){
        uint k=firstbitlow(jobs)&3u;
        jobs&=jobs-1u;
        TiPtDraw src=t;
        TiPtSurface dest=s.surface;
#if TI_PT_TEMPORAL
        if(k==0u){src=inv_draw;dest=ti_pt_previous(previous);}
#endif
        if(k==2u)src=v;
        TiPtShift value=ti_pt_shift(src,dest);
        if(k==0u)reverse_t=ti_luma(value.value.rgb)*value.jacobian;
        else if(k==1u)from_t=value;
        else from_s=value;
    }
#if TI_PT_SPATIAL
    ti_pt_cross[lane]=ti_luma(from_s.value.rgb)*from_s.jacobian;
    GroupMemoryBarrierWithGroupSync();
    if(spatial)reverse_s=ti_pt_cross[peer];
#endif
#if TI_PT_SHUFFLE
    reverse_t=ti_pt_collect(reverse_t,result_lane,temporal && s.draw.target>0);
#endif
    float ct=temporal?t.confidence:0,cs=float(spatial);
    float C=ct+cs;
    // Keep a share of the full, unresampled camera estimate. Divide
    // its half-sample budget across the available pairwise proposals.
    // Base this blend on confidence only, never on light or visibility.
    // With no partners norm*fresh == 1 and history gets the fresh draw.
    float fresh=0.5f/max(1.0f,C);
    float norm=rcp(fresh+C);
    float paired=ct*ti_pt_keep(s.draw.target,reverse_t,C)+cs*ti_pt_keep(s.draw.target,reverse_s,C);
    float wp=paired*s.draw.mass;
    float pt=ti_luma(from_t.value.rgb),ps=ti_luma(from_s.value.rgb);
    float wt=ti_pt_weight(t,pt,from_t.jacobian,C);
    float ws=ti_pt_weight(v,ps,from_s.jacobian,C);
    estimate.rgb=norm*(estimate.rgb*fresh+s.selected.rgb*wp+from_t.value.rgb*wt+from_s.value.rgb*ws);
    estimate.diffuse=norm*(estimate.diffuse*fresh+s.selected.diffuse*wp+from_t.value.diffuse*wt+from_s.value.diffuse*ws);
#if TI_PT_TEMPORAL
    float confidence=s.draw.confidence;
    float takeT=wt*pt,takeS=ws*ps;
    float mass=s.draw.mass*fresh+wp+takeT+takeS;
    float pick=ti_pt_random(p,129u)*mass;
    if(pick<takeT+takeS){
        if(pick<takeT){
            s.draw=t;
            s.draw.target=pt;
            s.draw.link.density=from_t.link.density;
        }else{
            s.draw=v;
            s.draw.target=ps;
            s.draw.link.density=from_s.link.density;
        }
    }
    s.draw.mass=mass*norm;
#if TI_PT_UNIT_CONFIDENCE
    s.draw.confidence=confidence;
#else
    s.draw.confidence=min(confidence+C,255.f);
#endif
    if(all(p<settings.region.xy))ti_pt_store(p,s.surface,s.draw);
#endif
    if(s.draw.confidence==0)return rgb;
#if TI_DISTANT_PATH
    g.diffuse=estimate.diffuse;
    return estimate.rgb;
#else
    // Preserve primary emission and volume paths. Only the sampled
    // surface contribution changes ownership.
    g.diffuse=max(0,g.diffuse-s.paid.diffuse)+estimate.diffuse;
    return max(0,rgb-s.paid.rgb)+estimate.rgb;
#endif
}
