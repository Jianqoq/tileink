// Split radiance cascades after Freeman, Sannikov and Pitt-Francis
// (H1 in docs/native/research-credits.md). Construct at visible receivers.
// A ray with its first hit in interval k deposits transmission in levels
// below k and radiance in k. It says nothing about any farther interval.
#define HY_LEVELS TI_RAW(0u).w
#define HY_PITCH asfloat(TI_RAW(21u).x)
#define HY_DIRS TI_RAW(21u).y
#define HY_CAPACITY TI_RAW(21u).z
#if !HY_REAR_ONLY
struct HyCascade {
    uint level,base,slots,bins;
    float pitch;
};
HyCascade hy_cascade(uint level) {
    HyCascade c;
    c.level=level;
    c.base=0;
    [loop]for(uint i=0;i<level;i++) {
        uint scale=1u<<(2u*i);
        c.base+=max(1u,HY_CAPACITY/scale)*(16u+32u*HY_DIRS*scale);
    }
    c.slots=max(1u,HY_CAPACITY>>(2u*level));
    c.bins=HY_DIRS<<(2u*level);
    c.pitch=HY_PITCH*float(1u<<level);
    return c;
}
uint hy_bin(HyCascade c,uint slot,uint k) {
    return c.base+16u*c.slots+(slot*c.bins+k)*32u;
}
uint4 hy_cell(uint2 p,HyCascade c) {
    return hy_home(p,c.pitch);
}
uint hy_index_mask(){return (1u<<(firstbithigh(HY_SIZE.x*HY_SIZE.y)+1u))-1u;}
uint hy_owner(uint ticket){return (ticket&hy_index_mask())-1u;}
uint hy_cell_hash(uint4 key) {
    return hy_hash(hy_hash(key.x)^hy_hash(key.y+1u)^hy_hash(key.z+2u)^hy_hash(key.w+3u));
}
uint hy_slot(HyCascade c,uint4 key,uint2 p) {
    uint h=hy_cell_hash(key);
#if HY_GATHER
    // After the last merge, the directory holds contiguous signatures.
    // Fetch the whole probe sequence, then verify full keys on matches.
    // Hash collisions (including zero remapped to one) never alias cells.
    uint first=h&(c.slots-1u);
    uint tag=max(h,1u);
    // Only level zero is gathered. The minimum base capacity is 64.
    uint4 lo=frame_grid.Load4(4u*first);
    uint4 hi=frame_grid.Load4(4u*(first+4u));
    uint bits=dot(uint4(lo==tag),uint4(1,2,4,8))+dot(uint4(hi==tag),uint4(16,32,64,128));
    [loop]while(bits!=0u){
        uint slot=(first+firstbitlow(bits))&(c.slots-1u);
        if(all(frame_grid.Load4(hy_bin(c,slot,0u)+16u)==key))return slot;
        bits&=bits-1u;
    }
#else
    [loop]for(uint i=0;i<min(8u,c.slots);i++) {
        uint slot=(h+i)&(c.slots-1u);
        uint addr=c.base+slot*4u;
        uint owner;
#if HY_PROBE
        // An immutable pixel index is an atomic pointer to the entire key.
        frame_grid.InterlockedCompareExchange(addr,0u,(p.y*HY_SIZE.x+p.x+1u)|(h&~hy_index_mask()),owner);
        if(owner==0u)return slot;
#else
        owner=frame_grid.Load(addr);
        if(owner==0u)break;
#endif
        if(((h^owner)&~hy_index_mask())==0u && all(hy_cell(hy_coord(hy_owner(owner)),c)==key))return slot;
    }
#endif
    return ~0u;
}
#if HY_PROBE
// A pair of 32-bit adds with carry works without GPU int64/float atomics.
// A bucket accumulates each channel at 20 fractional bits. The HDR bound
// prevents overflow even for a single probe covering the entire image.
void hy_add(uint addr,float x) {
    float hi=min(x/4096.0f,4294967040.0f/float(HY_SIZE.x*HY_SIZE.y));
    uint low=uint(frac(hi)*4294967296.0f);
    uint old;
    frame_grid.InterlockedAdd(addr,low,old);
    uint high=uint(hi)+uint(old>~low);
    if(high!=0u)frame_grid.InterlockedAdd(addr+4u,high);
}

#endif
#endif
#if HY_PROBE
// A clear thin sheet or a perfect mirror has no primary diffuse lobe.
// Feed its actual receiver to diffuse NRD. A zero tag leaves the ordinary
// walker in charge of misses and unsupported optical chains (M1, M5, D81).
#if HY_SHEET_GUIDES
float3 hy_previous_point(TiHit h,out bool valid) {
#if HY_SOFTWARE
    return hy_prior(h,valid);
#else
    valid=true;
    uint table=TI_RAW(40u).w;
    if(table<=1u)return h.position;
    uint obj;
    float3 local=ti_object_local(h,table,obj);
    valid=obj!=~0u;
    if(!valid)return h.position;
    return mul(ti_old_model(obj),float4(local,1));
#endif
}

// For changing instances map two independent tangents back as well.
float3 hy_old_plane(float3 pointNow,float3 n,float4 face,out float3 anchor,inout bool valid) {
#if !HY_SOFTWARE
    if(TI_RAW(40u).w<=1u){anchor=pointNow;return n;}
#endif
    TiHit mirror=(TiHit)0;
    mirror.obj=uint(face.x);mirror.prim=uint(face.y);
    mirror.position=pointNow;mirror.uv=face.zw;
    bool a,b,c;
    anchor=hy_previous_point(mirror,a);
#if HY_SOFTWARE
    float3 axis=hy_axis(n);
    mirror.position=pointNow+axis;
    float3 du=hy_previous_point(mirror,b)-anchor;
    mirror.position=pointNow+cross(n,axis);
    float3 dv=hy_previous_point(mirror,c)-anchor;
#else
    mirror.uv=face.zw+float2(1,0);
    float3 du=hy_previous_point(mirror,b)-anchor;
    mirror.uv=face.zw+float2(0,1);
    float3 dv=hy_previous_point(mirror,c)-anchor;
#endif
    float3 normal=cross(du,dv);
    valid=valid && a && b && c && dot(normal,normal)>1e-20f;
    return hy_unit(normal,n);
}
// Unfold in reverse optical order (D104). Append x - 2*n*(dot(x,n)-d)
// on the right, leaving the product of earlier turns on the left.
void hy_append_mirror(inout float3x3 r,inout float3 offset,float4 plane) {
    offset+=mul(r,2*plane.xyz*plane.w);
    r[0]=reflect(r[0],plane.xyz);
    r[1]=reflect(r[1],plane.xyz);
    r[2]=reflect(r[2],plane.xyz);
}
void hy_rear_probe(uint2 p,HySurface pane,uint rearPixels) {
    TI_STORE(p,float4(0,0,0,0));
    float3 start=TI_LOAD(receivers,hy_plane(p,3u)).xyz;
    float3 v=normalize(HY_CAMERA-start);
    float4 face=TI_LOAD(receivers,hy_plane(p,1u));
    uint2 id=uint2(face.xy);
    bool mirror=hy_mirror_demodulation(pane);
    float3 anchor=start;
    // Carry the delta chain to the first diffuse receiver (D1, D59,
    // D78, D89). A refracted path preserves its stack for illumination.
    // Unsupported hits leave the optical walker in charge of the pixel.
    uint remaining=TI_RAW(20u).w;
    float2 cone=ti_camera_cone(start);
    float3 beta=1;
    HySurface m=pane;
    TiHit hit;
    bool bounce=mirror;
    float4 plane=0;
    float3 ray=-v;
    float apparent=0;
    bool bent=false;
#if HY_ENCLOSED || HY_TRANSMISSION_REAR
#if HY_ENCLOSED
    TiMedia media=hy_camera_volumes();
#else
    TiMedia media=ti_media(1);
#endif
    TiHit from=(TiHit)0;
    from.obj=id.x;from.prim=id.y;from.uv=face.zw;
    from.normal=m.g;from.position=start;
    from.t=length(start-HY_CAMERA);
    uint glossSeed=hy_seed(p,0xa1c569afu);
#endif
#if HY_TRANSMISSION_REAR && TI_POINT_PROGRAM
    uint region=ti_program_camera();
    float3 segmentLight=0;
#endif
    float3x3 rotation=float3x3(1,0,0,0,1,0,0,0,1),priorRotation=rotation;
    float3 offset=0,priorOffset=0;
    bool planesValid=true,turned=false;
    [loop]for(uint event=0u;;event++) {
        if(event>=HY_OPTICAL_BOUNCES || dot(v,m.g)<=0)return;
        float eta=1;
        if(bounce) {
            plane=float4(m.g,dot(m.g,start));
            if(event>0u){
                float3 oldAnchor;
                float3 oldN=hy_old_plane(start,m.n,float4(id,hit.uv),oldAnchor,planesValid);
                hy_append_mirror(priorRotation,priorOffset,float4(oldN,dot(oldN,oldAnchor)));
                hy_append_mirror(rotation,offset,float4(m.n,dot(m.n,start)));
                turned=true;
            }
            beta*=hy_interface(m,dot(m.n,v));
            v=reflect(v,m.n);
            if(dot(v,m.g)>=0)return;
            bounce=false;
        }else{
            bool through=true;
            if((m.boundary&2u)!=0u) {
#if HY_ENCLOSED || HY_TRANSMISSION_REAR
                if(mirror)return;
#if HY_DISPERSION
                // A single rear guide cannot represent separated endpoints.
                if(read_image(0,int2(3,uint(m.row))).w!=0)return;
#endif
                bent=true;
                TiInterface edge=hy_boundary(media,id.x,m);
                eta=edge.from_ior/edge.to_ior;
                float3 micro=hy_micro(m,v,hy_draw(glossSeed));
                float cosT;
                float f=ti_glass_fresnel(saturate(dot(v,micro)),eta,cosT);
                if(eta>1 && cosT==0){
                    // Primary TIR belongs to the reflection branch. A
                    // Later smooth turns keep the medium and layer. The
                    // The separate transmission pass uses the sampled micro-normal.
                    if(event==0u)return;
#if !HY_TRANSMISSION_REAR
                    if(!hy_delta(m))return;
#endif
                    through=false;
                    float3 outDir=reflect(-v,micro);
                    if(dot(outDir,m.g)<=0)return;
#if HY_TRANSMISSION_REAR
                    float nl=dot(outDir,m.n);
                    if(nl<=0)return;
                    beta*=hy_interface(m,dot(v,micro),m.transmit,1)*
                          hy_escape(m,saturate(dot(m.n,v)),nl);
#endif
                    float3 oldAnchor;
                    float3 oldN=hy_old_plane(start,micro,float4(id,from.uv),oldAnchor,planesValid);
                    hy_append_mirror(priorRotation,priorOffset,float4(oldN,dot(oldN,oldAnchor)));
                    hy_append_mirror(rotation,offset,float4(micro,dot(micro,start)));
                    turned=true;
                    start=ti_scatter_origin(from,false,true,v,media.depth>0u);
                    eta=1;
                    v=-normalize(outDir);
                }else{
                    uint charge=edge.op==2u?0u:1u;
                    if(charge>remaining)return;
                    remaining-=charge;
                    float3 outDir=refract(-v,micro,eta);
                    if(f>=1 || dot(outDir,m.g)>=0)return;
                    start=ti_scatter_origin(from,true,true,v,media.depth>0u);
                    if(!ti_cross(media,edge,id.x))return;
                    beta*=m.color*(1-f);
                    v=-normalize(outDir);
                }
#else
                return;
#endif
            }else{
                if(remaining==0u)return;
                remaining--;
                beta*=hy_sheet_weight(m,v);
#if HY_TRANSMISSION_REAR
                start=ti_scatter_origin(from,true,false,v,false);
#endif
            }
#if HY_TRANSMISSION_REAR && TI_POINT_PROGRAM
            if(through)region=ti_program_cross(region,uint(m.row),(m.boundary&1u)!=0u);
#endif
        }
        if(!hy_closest(start,-v,id,m.g,hit))return;
#if HY_TRANSMISSION_REAR && TI_POINT_PROGRAM
        ti_program_segment(region,false,start,-v,hit.t,p,event,beta,segmentLight);
#endif
#if HY_ENCLOSED
        if(media.depth>0u){
            TiVolume volume=ti_volume(media);
            if(volume.rate>0)return;
            beta*=ti_beer(volume,hit.t,true);
        }
#endif
#if HY_ENCLOSED || HY_TRANSMISSION_REAR
        // A volume retains its IOR after a transition. An open interface
        // bends the ray without pushing a volume; use its relative index.
        // Use physical distance for transport and only approximate guide depth.
        float ior=ti_current_ior(media);
#if HY_TRANSMISSION_REAR
        if((m.boundary&6u)==6u)ior=rcp(eta);
#endif
        apparent+=hit.t/ior;
#endif
        cone=ti_advance_cone(cone,hit.t,m.rough*m.rough,eta);
        m=hy_decode(hit,v,false,cone.x);
        // D107. In a pure reflection chain, a physical mirror can be
        // behind the eye. Only the unfolded point needs a camera depth.
        bounce=mirror && m.metal==1 && m.transmit==0 && hy_delta(m) && hy_trace_specular(m);
        if(any(m.emission>0) || (!bounce && (m.transmit==0 || !hy_rear_candidate(m))))break;
        start=hit.position;
#if HY_ENCLOSED || HY_TRANSMISSION_REAR
        from=hit;
#endif
        id=uint2(hit.obj,hit.prim);
    }
    // Shade in world space, guide in camera space. A real point behind
    // the eye can have a valid, positive-depth virtual image (M1).
    if(bent)m.depth=hy_project(12u,anchor+ray*apparent).w;
    if(mirror){
        float3 image=turned?mul(rotation,hit.position)+offset:hit.position;
        m.depth=hy_project(12u,anchor+reflect(image-anchor,pane.n)).w;
    }
    float3 albedo=hy_diffuse(m);
    bool specularDominant=ti_luma(m.f0)>=ti_luma(albedo);
#if HY_TRANSMISSION_REAR
    // D119. F0 greater than a dark albedo does not imply a narrow specular lobe.
    // Reserve a separate signal for metal-dominated or narrow reflections.
    // The user budget for tracing reflections does not classify receivers.
    if(!mirror)specularDominant=specularDominant && (m.metal>0 || hy_narrow_specular(m));
#endif
    if(m.live<=0 || m.transmit>0 || m.back>0 || any(m.emission>0) || !any(albedo>0) ||
       m.depth<=0 || m.depth>=HY_NRD_RANGE || specularDominant)return;
    uint3 q=uint3(saturate(beta*albedo)*255+0.5f);
    if(!any(q))return;
    uint seed=hy_seed(p,0xada46a1bu);
    bool visible=false;
#if !HY_SAMPLES
    // A diffuse receiver in a mirror needs explicit emitter sampling,
    // especially for small solid angles (PBRT 13.4, D27). Its diffuse
    // continuation must then skip directly visible emission.
    visible=!bent && !mirror && settings.region.z>settings.features.w;
#endif
    float3 irr;
    uint2 receiver=uint2(hit.obj,hit.prim);
    float3 direct=hy_sample_light(m,hit.position,v,receiver,seed,false,irr,false,visible,true,true,true);
    // A moving blocker changes the shadow without moving the receiver.
    // Bypass diffuse NRD only for deterministic lighting, once per optical pixel.
    if(settings.options.w>0u) {
        float3 stable=hy_exact_lights(m,hit.position,v,receiver,true,hit.uv);
        hy_direct_rw[p]+=float4(beta*stable,0);
    }
    float3 highlight=max(0,direct-albedo*irr);
    float3 indirect;
    bool diffuse;
    float distance;
    uint diffuseLimit=~0u;
#if HY_ADAPTIVE_GLASS
    // Thin sheets and oriented open interfaces do not enclose a medium.
    // Keep the volume walk inside closed dielectrics at its full budget.
    if(!mirror && (pane.boundary&6u)!=2u && media.depth==0u){
        // Per-pixel GI appends one rear entry per eligible glass pixel.
        float coverage=float(rearPixels)/float(HY_SIZE.x*HY_SIZE.y);
        // Leave smaller panes at full quality. Ramp in only as their
        // receiver work becomes a major share of the frame.
        float pressure=asfloat(TI_RAW(33u).y)*smoothstep(0.28f,0.38f,coverage);
        if(pressure>=1)diffuseLimit=0u;
        else if(pressure>0){
            // Alternate adjacent path lengths using a separate random draw.
            float depth=(bent?2.f:3.f)*(1-pressure);
            uint budgetSeed=hy_seed(p,0x285c41abu);
            diffuseLimit=uint(floor(depth))+uint(hy_next(budgetSeed)<frac(depth));
        }
    }
#endif
#if HY_ENCLOSED
    if(bent){
        distance=HY_INF;
        if(diffuseLimit!=0u)
            irr+=hy_embedded(hit,m,v,media,hy_seed(p,0x936a870cu),remaining,distance,
                             false,0u,diffuseLimit);
    }else
#endif
    {
        float3 next=hy_extend(hit,m,v,hy_seed(p,0x936a870cu),
                              visible?HY_VISIBLE_EMITTERS:HY_TRANSMITTED_MATTE,
                              remaining,diffuse,indirect,distance,p,plane,diffuseLimit);
        if(diffuse)irr+=next/max(albedo,1.e-6f);
        else highlight+=next;
    }
    bool valid;
    float3 previous=hy_previous_point(hit,valid);
    if(turned){
        float3 image=mul(priorRotation,previous)+priorOffset;
        if(bent){
            float3 motion=image-(mul(rotation,hit.position)+offset);
            previous=anchor+ray*apparent+motion;
        }else previous=image;
        m.n=mul(rotation,m.n);
        valid=valid && planesValid;
    }else if(bent)previous+=anchor+ray*apparent-hit.position;
    if(mirror){
        float3 oldAnchor;
        float3 oldN=hy_old_plane(anchor,pane.n,face,oldAnchor,valid);
        previous=oldAnchor+reflect(previous-oldAnchor,oldN);
        m.n=reflect(m.n,pane.n);
    }
    float4 clip=hy_project(16u,previous);
    valid=valid && clip.w>0 && clip.z>=0 && clip.z<=clip.w;
    float2 mv=valid?hy_pixel(clip)-float2(p):float2(HY_INF,HY_INF);
    hy_write_guides(p,m,mv);
    uint packed=q.x|(q.y<<8u)|(q.z<<16u);
#if HY_TRANSMISSION_REAR
    // PSR (D1, D81): modulate the filtered radiance with the receiver
    // response. Include its reflected highlights here so only the pane's
    // front reflection uses the original specular guides.
    if(!mirror){
        q=max(q,1u);
        packed=q.x|(q.y<<8u)|(q.z<<16u);
        float3 response=float3(q)*(1.f/255.f);
        float3 transmitted=beta*(albedo*irr+highlight);
#if TI_POINT_PROGRAM
        transmitted+=segmentLight;
#endif
        feedback_out[p]=float4(hy_clean(transmitted/response),distance);
        TI_STORE(p,float4(0,0,0,-float(packed)));
        return;
    }
#endif
    feedback_out[p]=float4(hy_clean(irr),distance);
    TI_STORE(p,float4(hy_clean(beta*highlight),-float(packed)));
}
#endif

void hy_probe(uint2 launch) {
    uint index=hy_task_index(launch);
    uint2 counts=next_queue.Load2(0u);
#if HY_GROUPED_FRONT
    uint item;
    bool joint;
    if(!hy_front_task(index,item,joint))return;
#else
    // Separate the two disjoint lists for high-complexity traversal.
    // D94. No copy, reclassification, or additional queue is needed.
#if HY_REAR_ONLY
    if(index>=counts.y)return;
    index=HY_SIZE.x*HY_SIZE.y-1u-index;
#elif HY_SHEET_GUIDES
    if(index>=counts.x+counts.y)return;
    if(index>=counts.x)index=HY_SIZE.x*HY_SIZE.y-1u-(index-counts.x);
#else
    if(index>=counts.x)return;
#endif
    uint item=next_queue.Load(16u+index*4u);
#endif
    uint2 p=hy_coord(item&HY_PIXEL_MASK);
    HySurface m=hy_load(gbuf,p);
#if HY_REAR_ONLY
    hy_rear_probe(p,m,counts.y);
#else
#if HY_SHEET_GUIDES
    if(hy_rear_candidate(m)) {
        hy_rear_probe(p,m,counts.y);
        return;
    }
#endif
    float3 value=0;
    float t=HY_INF;
#if !HY_GROUPED_FRONT
    bool joint=(item&HY_JOINT)!=0;
#endif
    float3 emitted=0;
    bool resume=false,sampledSheet=false;
    float3 firstLight=0;
    if(any(hy_diffuse(m)>0)){
        float3 pos=TI_LOAD(receivers,hy_plane(p,3u)).xyz;
        uint2 id=uint2(TI_LOAD(receivers,hy_plane(p,1u)).xy);
        uint seed=hy_seed(p,0x8ca02747u);
        float2 u=hy_draw(seed);
        float3 eye=normalize(HY_CAMERA-pos);
        // D112. Independently choose one proposed mirror plane from
        // the immutable rear queue. Conditional on any choice, the two
        // estimators partition paths by their *actual* first hit. No
        // plane PDF factor, no loss when the list omits a hidden mirror.
        float4 candidate=0;
#if HY_PROBE && !TI_DISTANT
        if(!joint && counts.y>0u && TI_RAW(25u).w>TI_RAW(25u).z) {
            uint planeSeed=hy_seed(p,0x0fc8b94cu);
            uint pick=min(uint(hy_next(planeSeed)*float(counts.y)),counts.y-1u);
            uint at=HY_SIZE.x*HY_SIZE.y-1u-pick;
            uint2 q=hy_coord(next_queue.Load(16u+at*4u)&HY_PIXEL_MASK);
            HySurface face=hy_load(gbuf,q);
            if(hy_mirror_demodulation(face))candidate=float4(face.g,dot(face.g,TI_LOAD(receivers,hy_plane(q,3u)).xyz));
        }
#endif
#if HY_PROBE_FIRST_REPLAY
        uint address=hy_front_hit_address(index);
        float4 ray=asfloat(hy_front_queue.Load4(address));
        float3 d=ray.xyz;
        if(ray.w<0)t=0;
        else if(ray.w<HY_INF){
            uint4 record=hy_front_queue.Load4(address+16u);
            TiHit hit=(TiHit)0;
            hit.t=ray.w;
            hit.obj=record.x;
            hit.prim=record.y;
            hit.uv=asfloat(record.zw);
#else
        float3 d=hy_probe_direction(p,m,eye,u,joint);
        TiHit hit;
        if(hy_probe_below_surface(m,d,joint))t=0;
        else if(hy_closest(pos,d,id,m.g,hit)){
#endif
            t=hit.t;
            // A replayed optical hit must see the same direction and mip
            // footprint as the probe which classified its interface.
            float spread=joint?m.rough*m.rough:0;
            float diameter=ti_advance_cone(ti_camera_cone(pos),hit.t,spread,1).x;
            HySurface bounce=hy_decode(hit,-d,false,diameter);
            // The diffuse estimate gets direct emitters from NEE. Keep them
            // separate so only the reflection signal sees the ray's emission.
            if(joint)emitted=bounce.emission;
#if HY_LOCAL_SAMPLES
            if(joint && any(emitted>0) && hy_local_receiver(m))emitted*=hy_residual(hit.obj,pos);
#endif
            resume=bounce.live>0 && bounce.transmit>0 && bounce.metal<1;
            // The current emission and direct lighting survive even if we
            // skip tracing through a secondary sheet. Only the optical
            // walker compensates the contribution beyond that interface.
            // Closed media and oriented boundaries always reach the walker.
            sampledSheet=joint && resume && hy_joint_filtered(m) && TI_RAW(23u).z!=0u &&
                asfloat(TI_RAW(20u).z)<1 && (bounce.boundary&6u)==0u;
            uint ticket=hy_seed(p,0x3cb4fe91u);
            if(sampledSheet && hy_next(ticket)>=rcp(float(HY_SHEET_PERIOD)))resume=false;
            float3 direct=0;
            bool connect=bounce.transmit==0 && hy_connect_glossy(bounce);
            if(bounce.live>0)
                value=hy_sample_light(bounce,hit.position,-d,uint2(hit.obj,hit.prim),seed,false,direct,connect,false,true);
            firstLight=value;
            if(bounce.live>0){
                bool diffuse=false;
                float3 indirect=0;
                float unusedT;
                // A narrow mirror-to-light path is already a rare event.
                // A second 1/8 lottery here produced 8x impulses (D87).
#if HY_ENCLOSED
                if((bounce.boundary&6u)==2u && bounce.transmit>0 && bounce.metal<1) {
                    TiMedia media=hy_camera_volumes();
                    value+=hy_embedded(hit,bounce,-d,media,seed,TI_RAW(20u).w,unusedT,true);
                    if(media.depth>0u)value*=ti_beer(ti_volume(media),hit.t,true);
                }else
#endif
                value+=hy_extend(hit,bounce,-d,seed,HY_MIXED,TI_RAW(20u).w,diffuse,indirect,unusedT,p,candidate);
                if(HY_REUSE_SLOTS>0u && diffuse && bounce.back==0) {
                    uint a=hy_claim_irradiance(bounce,hit.position);
                    if(a!=0u){
                        hy_deposit(a,direct);
                        hy_deposit_indirect(a,indirect);
                    }
                }
            }
        }else if(joint)emitted=hy_sky(d);
        if(joint) {
            if(resume)hy_resume((p.x+p.y*HY_SIZE.x)|(sampledSheet?HY_SAMPLED_SHEET:0u));
            float weight=hy_joint_weight(m,eye,d);
            // At a sampled interface only the walker estimates transmission
            // for the glossy signal. The probe extension still feeds GI.
            float3 optical=sampledSheet?firstLight:value;
            float3 radiance=hy_cos_weight(m,eye,d)*(emitted+optical)*weight;
            value*=weight;
            if(!resume)feedback_out[p]=hy_reflected(hy_clean(radiance),t,t>=HY_INF?3:(t>0?2:0));
        }
#if HY_PROBE && !TI_DISTANT
        // The gather applies the diffuse interface weight once.
        if(any(candidate.xyz!=0))
            value+=hy_plane_irradiance(pos,id,m,candidate,hy_seed(p,0x14a31cc3u));
#endif
        uint direction=min(uint(u.x*HY_DIRS),HY_DIRS-1u);
        u.x=frac(u.x*HY_DIRS);
        // The receiver stays fixed across intervals. Advance the directory
        // offsets alongside the interval instead of summing earlier levels.
        int3 cellNormal=int3(round(m.n*8));
        HyCascade c=hy_cascade(0u);
        [loop]for(uint level=0;level<HY_LEVELS;level++) {
            uint slot=hy_slot(c,hy_home(pos,cellNormal,c.pitch),p);
            bool last=level+1u==HY_LEVELS || t<=HY_PITCH*4*float(1u<<(2u*level));
            if(slot!=~0u){
                uint addr=hy_bin(c,slot,direction);
                frame_grid.InterlockedAdd(addr,1u);
                if(last){
                    frame_grid.InterlockedAdd(addr+4u,1u);
                    if(!any(value>0))break;
                    hy_add(addr+8u,value.x);
                    hy_add(addr+16u,value.y);
                    hy_add(addr+24u,value.z);
                }
            }
            if(last)break;
            c.base+=c.slots*(16u+32u*c.bins);
            c.slots=max(1u,c.slots>>2u);
            c.bins*=4u;
            c.pitch*=2;
            u*=2;
            direction=direction*4u+uint(u.x)+2u*uint(u.y);
            u=frac(u);
        }
    }
    // Preserve the exact path for table exhaustion and unfilled cones.
    TI_STORE(p,float4(value,t));
#endif
}
#endif
#if HY_MERGE || HY_GATHER
// Cell centers live at half-integers. The plane offset is local to the
// cell so that a large world coordinate never enters a normal dot product.
struct HyStencil {
    int3 cell, q;
    float3 f;
    int plane, lo, hi;
};
HyStencil hy_stencil(float3 x,int3 q) {
    HyStencil s;
    s.cell=int3(floor(x-0.5f));
    s.f=frac(x-0.5f);
    s.q=q;
    int3 a=min(q,int3(0,0,0)),b=max(q,int3(0,0,0));
    s.lo=2*(a.x+a.y+a.z);
    s.hi=2*(b.x+b.y+b.z);
    int3 home=int3(floor(x));
    int3 shift=(home-s.cell)*q;
    s.plane=int(round(2*dot(frac(x),float3(q))))+2*(shift.x+shift.y+shift.z);
    return s;
}
// Validate corners against the same oriented receiver plane. An empty
// corner contributes neither radiance nor weight, unlike a valid dark one.
uint hy_corner(HyCascade c,HyStencil s,uint i,out float w) {
    int3 a=int3(i&1u,(i>>1u)&1u,i>>2u);
    float3 t=lerp(1-s.f,s.f,float3(a));
    w=t.x*t.y*t.z;
    int3 j=s.q*a;
    int plane=s.plane-2*(j.x+j.y+j.z);
    if(w<=0 || plane<s.lo || plane>s.hi)return ~0u;
    return hy_slot(c,hy_key(s.cell+a,s.q,plane),0u);
}
#endif
#if HY_MERGE
float hy_sum(uint addr) {
    uint2 w=frame_grid.Load2(addr);
    return float(w.y)*4096.0f+float(w.x)*(1.0f/1048576.0f);
}
// Project the center onto the quantized plane, not onto the arbitrary
// first pixel that won insertion. That pixel can change between frames.
HyStencil hy_parent_stencil(uint slot,HyCascade c) {
    uint2 owner=hy_coord(hy_owner(frame_grid.Load(c.base+slot*4u)));
    float3 x=hy_lattice(TI_LOAD(receivers,hy_plane(owner,3u)).xyz,c.pitch);
    int3 q=int3(round(TI_LOAD(gbuf,owner).xyz*8));
    float3 axis=float3(q);
    float height=round(2*dot(frac(x),axis))*0.5f;
    float3 planeCenter=0.5f+axis*((height-dot(float3(0.5f,0.5f,0.5f),axis))/max(1,dot(axis,axis)));
    return hy_stencil((floor(x)+planeCenter)*0.5f,q);
}
float4 hy_interval(HyCascade c,uint slot,uint k) {
    uint addr=hy_bin(c,slot,k);
    uint2 count=frame_grid.Load2(addr);
    if(count.x==0u)return 0;
    float4 v=float4(hy_sum(addr+8u),hy_sum(addr+16u),hy_sum(addr+24u),float(count.y));
    if(count.y<count.x && c.level+1u<HY_LEVELS){
        HyCascade farther=hy_cascade(c.level+1u);
        HyStencil stencil=hy_parent_stencil(slot,c);
        float4 sum=0;
        [loop]for(uint corner=0;corner<8u;corner++) {
            float w;
            uint parent=hy_corner(farther,stencil,corner,w);
            if(parent==~0u)continue;
            float4 cone=0;
            [unroll]for(uint child=0;child<4;child++)
                cone+=asfloat(frame_grid.Load4(hy_bin(farther,parent,k*4u+child)));
            sum+=cone*w;
        }
        if(sum.w>0)v+=float(count.x-count.y)*(sum/sum.w);
    }
    return v/float(count.x);
}
// Compute the parent stencil only once per active probe. The same angular
// interpolation weights apply to every non-empty cone in this cell.
float4 hy_integrate(HyCascade c,uint slot) {
    HyCascade farther=hy_cascade(1u);
    uint parents[8];float weights[8];
    bool prepared=false;
    float4 result=0;
    [loop]for(uint k=0;k<c.bins;k++) {
        uint addr=hy_bin(c,slot,k);
        uint2 count=frame_grid.Load2(addr);
        if(count.x==0u)continue;
        float4 v=float4(hy_sum(addr+8u),hy_sum(addr+16u),hy_sum(addr+24u),float(count.y));
        if(count.y<count.x && HY_LEVELS>1u){
            if(!prepared){
                HyStencil stencil=hy_parent_stencil(slot,c);
                [unroll]for(uint j=0;j<8u;j++)
                    parents[j]=hy_corner(farther,stencil,j,weights[j]);
                prepared=true;
            }
            float4 sum=0;
            [unroll]for(uint corner=0;corner<8u;corner++) {
                if(parents[corner]==~0u)continue;
                float4 cone=0;
                [unroll]for(uint child=0;child<4;child++)
                    cone+=asfloat(frame_grid.Load4(hy_bin(farther,parents[corner],k*4u+child)));
                sum+=cone*weights[corner];
            }
            if(sum.w>0)v+=float(count.x-count.y)*(sum/sum.w);
        }
        result+=v/float(count.x);
    }
    return result;
}
// Dispatch back to front. A nonzero level needs its directional bins
// for the next interval. The finest level only feeds diffuse receivers,
// so integrate it once per probe and reuse the first bin for the result.
void hy_merge_intervals(uint2 p) {
    uint level=cache_read.Load(0);
    HyCascade c=hy_cascade(level);
    uint n=level==0u?c.slots:c.slots*c.bins;
    [loop]for(uint i=p.x+p.y*HY_SIZE.x;i<n;i+=HY_SIZE.x*HY_SIZE.y){
        if(level!=0u) {
            float4 v=hy_interval(c,i/c.bins,i%c.bins);
            frame_grid.Store4(hy_bin(c,i/c.bins,i%c.bins),asuint(v));
        } else if(frame_grid.Load(i*4u)!=0u) {
            uint4 key=hy_cell(hy_coord(hy_owner(frame_grid.Load(i*4u))),c);
            float4 v=hy_integrate(c,i);
            // At level zero each invocation owns this whole bin. Pack the
            // exact key beside the result, then replace its owner ticket.
            // The directory has four words per slot, so the seven wrap
            // entries fit without allocating another buffer.
            frame_grid.Store4(hy_bin(c,i,0u)+16u,key);
            uint tag=max(1u,hy_cell_hash(key));
            frame_grid.Store(4u*i,tag);
            if(i<7u)frame_grid.Store(4u*(c.slots+i),tag);
            frame_grid.Store4(hy_bin(c,i,0u),asuint(v));
        }
    }
}
#endif
#if HY_GATHER
float3 hy_gather(uint2 p, HySurface m, float ao, out float firstHit) {
    firstHit=0;
    float4 total=0;
    float support=0;
    float3 pos=TI_LOAD(receivers,hy_plane(p,3u)).xyz;
#if HY_SCREEN_PROBES
    bool intervalOnly=TI_LOAD(ambient,p).w==float(HY_INTERVAL_ONLY_TAG);
#endif
    if(any(hy_diffuse(m)>0)){
        HyCascade c=hy_cascade(0);
        HyStencil stencil=hy_stencil(hy_lattice(pos,c.pitch),int3(round(m.n*8)));
        [loop]for(uint i=0;i<8u;i++) {
            float w;
            uint slot=hy_corner(c,stencil,i,w);
            if(slot==~0u)continue;
            // Each occupied angular bin carries a confidence. Interpolate
            // numerator and confidence together to preserve constant light.
            total+=asfloat(frame_grid.Load4(hy_bin(c,slot,0u)))*w;
            support+=w;
        }
#if HY_SCREEN_PROBES
        if(intervalOnly && total.w<=0){
            uint slot=hy_slot(c,hy_home(p,c.pitch),p);
            if(slot!=~0u){
                total=asfloat(frame_grid.Load4(hy_bin(c,slot,0u)));
                support=1;
            }
        }
#endif
    }
    float confidence=saturate(total.w/max(support*float(HY_DIRS),1e-8f));
    float3 light=total.w>0?total.xyz/total.w:0;
    // The individual receiver path already includes the near geometry.
    // Only the interpolated field can lose the contact shadow (H3).
    light*=lerp(1,saturate(ao),confidence);
    // Angular coverage above controls occlusion. For the NRD input we
    // also need absolute spatial support. A lone trilinear corner can
    // cover every direction but contribute almost no weight here.
    bool filtered=TI_RAW(23u).w==2u && m.depth<HY_NRD_RANGE;
#if HY_SCREEN_PROBES
    // A shared estimate has no local hit distance. If the intervals
    // are empty, the two actual observations preserve indirect energy.
    // Rare bright paths can spread here. See the Bistro experiment
    // in docs/native/experiments/bistro-render-graph-timing.md.
    if(intervalOnly){
        if(total.w<=0){
            float3 a=TI_LOAD(bounce_ray,hy_screen_probe_origin(p,0u)).rgb;
            float3 b=TI_LOAD(bounce_ray,hy_screen_probe_origin(p,1u)).rgb;
            light=0.5f*(a+b);
        }
    }else
#endif
    if(any(hy_diffuse(m)>0) && (total.w<=0 || filtered)){
        float tag=TI_LOAD(ambient,p).w;
        uint2 at=tag>1.5f?(hy_probe_anchor(p)^(tag>2.5f?1u.xx:0u.xx)):p;
        // The hit belongs to the probe that supplied the local sample.
        // A skipped lane in a shared quad has no distance of its own.
        float4 probe=TI_LOAD(bounce_ray,at);
        firstHit=probe.w;
        float diameter=(2*HY_DIRECT_KERNEL.x+1)*hy_pixel_width(m.depth);
        float covered=total.w*min(1,diameter/HY_PITCH);
        light=lerp(probe.rgb,light,covered/(covered+float(HY_DIRS)));
    }
    float3 v=hy_unit(HY_CAMERA-pos,m.n);
    // A broad lobe averages over visible facets instead of inheriting
    // the grazing extinction of a perfectly smooth interface.
    float3 weight=hy_matte_weight(m,dot(m.n,v));
    return hy_clean(light*weight);
}
#endif
