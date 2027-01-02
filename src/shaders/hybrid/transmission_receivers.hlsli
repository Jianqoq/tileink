void hy_store_rear_lighting(uint2 p,uint packed,float3 beta,float3 albedo,
                           float3 irr,float3 highlight,float3 segmentLight,float distance) {
    uint3 q=uint3(packed&255u,(packed>>8u)&255u,packed>>16u);
    float3 response=float3(q)*(1.f/255.f);
    float3 transmitted=beta*(albedo*irr+highlight);
#if TI_POINT_PROGRAM
    transmitted+=segmentLight;
#endif
    hy_rear_signal[p]=float4(hy_clean(transmitted/response),distance);
    TI_STORE(p,float4(0,0,0,-float(packed)));
}

#if HY_FINISH_REAR_MATTE
void hy_finish_rear_matte(uint2 launch) {
    uint index=hy_task_index(launch);
    if(index>=min(next_queue.Load(HY_MATTE_COUNT),HY_MATTE_CAPACITY))return;
    uint offset=HY_MATTE_BASE+index*HY_MATTE_BYTES;
    uint4 a=next_queue.Load4(offset),b=next_queue.Load4(offset+16u);
    uint4 c=next_queue.Load4(offset+32u),d=next_queue.Load4(offset+96u);
    float4 albedo=asfloat(next_queue.Load4(offset+48u));
    float4 matte=asfloat(next_queue.Load4(offset+64u));
    float4 beta=asfloat(next_queue.Load4(offset+80u));
    uint2 p=hy_coord(c.w);
    TiHit h=(TiHit)0;
    h.position=asfloat(a.xyz);h.normal=asfloat(b.xyz);h.obj=a.w;h.prim=b.w;
    HySurface m=(HySurface)0;
    m.g=h.normal;m.n=asfloat(c.xyz);m.eta=1.f;m.live=1;
    bool diffuse;
    float3 indirect;
    float distance;
    float3 next=hy_extend(h,m,0,hy_seed(p,0x936a870cu),HY_TRANSMITTED_MATTE,d.w,
                          diffuse,indirect,distance,p,0,~0u,albedo.xyz,matte.xyz);
    float4 pending=hy_rear_signal[p];
    float3 irr=asfloat(d.xyz);
    float3 highlight=pending.rgb;
    if(diffuse)irr+=next/max(albedo.xyz,1.e-6f);
    else highlight+=next;
    hy_store_rear_lighting(p,uint(pending.w),beta.xyz,albedo.xyz,irr,highlight,
                           float3(albedo.w,matte.w,beta.w),distance);
}
#else

#if HY_DEFER_REAR_MATTE
bool hy_defer_rear_matte(uint2 p,TiHit h,HySurface m,float3 v,uint layers,uint packed,
                        float3 beta,float3 albedo,float3 irr,float3 highlight,float3 segmentLight) {
    uint index=hy_reserve_matte();
    if(index>=HY_MATTE_CAPACITY)return false;
    uint offset=HY_MATTE_BASE+index*HY_MATTE_BYTES;
    next_queue.Store4(offset,uint4(asuint(h.position),h.obj));
    next_queue.Store4(offset+16u,uint4(asuint(m.g),h.prim));
    next_queue.Store4(offset+32u,uint4(asuint(m.n),p.x+p.y*HY_SIZE.x));
    next_queue.Store4(offset+48u,asuint(float4(albedo,segmentLight.x)));
    float3 matte=hy_matte_weight(m,saturate(dot(m.n,v)));
    next_queue.Store4(offset+64u,asuint(float4(matte,segmentLight.y)));
    next_queue.Store4(offset+80u,asuint(float4(beta,segmentLight.z)));
    next_queue.Store4(offset+96u,uint4(asuint(irr),layers));
    // The 24-bit reconstruction factor is exactly representable as a float.
    // The consumer replaces these temporary values before REBLUR packing.
    hy_rear_signal[p]=float4(highlight,float(packed));
    return true;
}
#endif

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
void hy_shade_transmission_receiver(uint2 p,HySurface pane,uint rearPixels) {
    TI_STORE(p,float4(0,0,0,0));
    float3 start=TI_LOAD(receivers,hy_plane(p,3u)).xyz;
    float3 v=normalize(HY_CAMERA-start);
    float4 face=TI_LOAD(receivers,hy_plane(p,1u));
    uint2 id=uint2(face.xy);
    float3 anchor=start;
    // Carry the delta chain to the first diffuse receiver (D1, D59,
    // D78, D89). A refracted path preserves its stack for illumination.
    // Unsupported hits leave the optical walker in charge of the pixel.
    uint remaining=TI_RAW(20u).w;
    float2 cone=ti_camera_cone(start);
    float3 beta=1;
    HySurface m=pane;
    TiHit hit;
    float3 ray=-v;
    float apparent=0;
    bool bent=false;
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
    float3 segmentLight=0;
#if TI_POINT_PROGRAM
    uint region=ti_program_camera();
#endif
    float3x3 rotation=float3x3(1,0,0,0,1,0,0,0,1),priorRotation=rotation;
    float3 offset=0,priorOffset=0;
    bool planesValid=true,turned=false;
#if TI_POINT_COLOR
    // Refraction ray cones describe which texels the optical path spans.
    // For NRD's material factor, also carry the center through the sampled
    // planes. This uses the real hit sequence without another ray query.
    TiFootprint materialGuide=(TiFootprint)0;
    float3 guidePos=anchor,guideDir=ray;
#endif
    [loop]for(uint event=0u;;event++) {
        if(event>=HY_OPTICAL_BOUNCES || dot(v,m.g)<=0)return;
#if TI_POINT_COLOR
        if(any(guideDir!=0)){
            float nd=dot(guideDir,m.g);
            if(nd<-1e-5f)guidePos+=guideDir*(dot(start-guidePos,m.g)/nd);
            else guideDir=0;
        }
#endif
        float eta=1;
        bool through=true;
        if((m.boundary&2u)!=0u) {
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
                through=false;
                float3 outDir=reflect(-v,micro);
                if(dot(outDir,m.g)<=0)return;
                float nl=dot(outDir,m.n);
                if(nl<=0)return;
                beta*=hy_interface(m,dot(v,micro),m.transmit,1)*
                      hy_escape(m,saturate(dot(m.n,v)),nl);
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
#if TI_POINT_COLOR
                if(any(guideDir!=0)){
                    float3 central=refract(guideDir,m.n,eta);
                    guideDir=dot(central,m.g)<0?normalize(central):0;
                }
#endif
                if(f>=1 || dot(outDir,m.g)>=0)return;
                start=ti_scatter_origin(from,true,true,v,media.depth>0u);
                if(!ti_cross(media,edge,id.x))return;
                beta*=m.color*(1-f);
                v=-normalize(outDir);
            }
        }else{
            if(remaining==0u)return;
            remaining--;
            beta*=hy_sheet_weight(m,v);
            start=ti_scatter_origin(from,true,false,v,false);
        }
#if TI_POINT_PROGRAM
        if(through)region=ti_program_cross(region,uint(m.row),(m.boundary&1u)!=0u);
#endif
        if(!hy_closest(start,-v,id,m.g,hit))return;
#if TI_POINT_PROGRAM
        ti_program_segment(region,false,start,-v,hit.t,p,event,beta,segmentLight);
#endif
#if HY_ENCLOSED
        if(media.depth>0u){
            TiVolume volume=ti_volume(media);
            if(volume.rate>0)return;
            beta*=ti_beer(volume,hit.t,true);
        }
#endif
        // A volume retains its IOR after a transition. An open interface
        // bends the ray without pushing a volume; use its relative index.
        // Use physical distance for transport and only approximate guide depth.
        float ior=ti_current_ior(media);
        if((m.boundary&6u)==6u)ior=rcp(eta);
        apparent+=hit.t/ior;
        cone=ti_advance_cone(cone,hit.t,m.rough*m.rough,eta);
#if TI_POINT_COLOR
        materialGuide.receiverRay=bent && !turned?guideDir:0;
        materialGuide.receiverOriginDelta=guidePos-start;
        m=hy_decode(hit,v,false,cone.x,materialGuide);
#else
        m=hy_decode(hit,v,false,cone.x);
#endif
        if(any(m.emission>0) || m.transmit==0 || !hy_rear_candidate(m))break;
        start=hit.position;
        from=hit;
        id=uint2(hit.obj,hit.prim);
    }
    // Shade in world space, guide in camera space. A real point behind
    // the eye can have a valid, positive-depth virtual image (M1).
    if(bent)m.depth=hy_project(12u,anchor+ray*apparent).w;
    float3 albedo=hy_diffuse(m);
    // D119. F0 greater than a dark albedo does not imply a narrow specular lobe.
    // Reserve a separate signal for metal-dominated or narrow reflections.
    // The user budget for tracing reflections does not classify receivers.
    bool specularDominant=ti_luma(m.f0)>=ti_luma(albedo) &&
                          (m.metal>0 || hy_narrow_specular(m));
    if(m.live<=0 || m.transmit>0 || m.back>0 || any(m.emission>0) || !any(albedo>0) ||
       m.depth<=0 || m.depth>=HY_NRD_RANGE || specularDominant)return;
    uint3 q=uint3(saturate(beta*albedo)*255+0.5f);
    if(!any(q))return;
    uint seed=hy_seed(p,0xada46a1bu);
    bool visible=false;
#if !HY_SAMPLES
    // If area-light sampling covers directly visible emission, exclude it
    // from the diffuse continuation (PBRT 13.4, D27).
    visible=!bent && settings.region.z>settings.features.w;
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
    bool valid;
    float3 previous=hy_previous_point(hit,valid);
    if(turned){
        float3 image=mul(priorRotation,previous)+priorOffset;
        if(bent){
            float3 motion=image-(mul(rotation,hit.position)+offset);
            previous=anchor+ray*apparent+motion;
        }else previous=image;
        valid=valid && planesValid;
    }else if(bent)previous+=anchor+ray*apparent-hit.position;
    float4 clip=hy_project(16u,previous);
    valid=valid && clip.w>0 && clip.z>=0 && clip.z<=clip.w;
    float2 mv=valid?hy_pixel(clip)-float2(p):float2(HY_INF,HY_INF);
    HySurface guide=m;
    if(turned)guide.n=mul(rotation,m.n);
    hy_write_guides(p,guide,mv);
    // PSR (D1, D81): modulate the filtered radiance with the receiver
    // response. Include its reflected highlights here so only the pane's
    // front reflection uses the original specular guides.
#if TI_POINT_COLOR
    if(m.metal==0 && any(materialGuide.receiverUv.xy!=materialGuide.receiverUv.zw)){
        uint w,h;
        path_maps[0].GetDimensions(w,h);
        float2 size=float2(w,h);
        int2 sampled=clamp(int2(floor(materialGuide.receiverUv.xy*size)),0,int2(w,h)-1);
        int2 stable=clamp(int2(floor(materialGuide.receiverUv.zw*size)),0,int2(w,h)-1);
        if(any(sampled!=stable)){
            float3 from=decode_srgb(path_maps[0].Load(int3(sampled,0)).rgb);
            float3 to=decode_srgb(path_maps[0].Load(int3(stable,0)).rgb);
            // This factor only conditions reconstruction. Dividing and
            // multiplying by it leaves the sampled transport in the NRD
            // signal, even where the sampled texel has a zero channel.
            float3 stableAlbedo=lerp(to,albedo*to/max(from,1e-5f),float3(from>1e-5f));
            q=uint3(saturate(beta*stableAlbedo)*255+0.5f);
        }
    }
#endif
    q=max(q,1u);
    uint packed=q.x|(q.y<<8u)|(q.z<<16u);
#if HY_DEFER_REAR_MATTE
    // Separate the full diffuse continuation from the variable-length glass
    // walk. The legacy visible-emitter mode has a different first lobe.
    if(!visible && hy_defer_rear_matte(p,hit,m,v,remaining,packed,beta,albedo,irr,highlight,segmentLight))return;
#endif
    float3 indirect;
    bool diffuse;
    float distance;
    uint diffuseLimit=~0u;
#if HY_ADAPTIVE_GLASS
    // Thin sheets and oriented open interfaces do not enclose a medium.
    // Keep the volume walk inside closed dielectrics at its full budget.
    if((pane.boundary&6u)!=2u && media.depth==0u){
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
                              remaining,diffuse,indirect,distance,p,0,diffuseLimit);
        if(diffuse)irr+=next/max(albedo,1.e-6f);
        else highlight+=next;
    }
    hy_store_rear_lighting(p,packed,beta,albedo,irr,highlight,segmentLight,distance);
}

void hy_rear_transmission(uint2 launch) {
    uint index=hy_task_index(launch);
    uint count=next_queue.Load(4u);
    if(index>=count)return;
    uint tail=HY_SIZE.x*HY_SIZE.y-1u-index;
    uint item=next_queue.Load(16u+tail*4u);
    uint2 p=hy_coord(item & HY_PIXEL_MASK);
    hy_shade_transmission_receiver(p,hy_load(gbuf,p),count);
}
#endif
