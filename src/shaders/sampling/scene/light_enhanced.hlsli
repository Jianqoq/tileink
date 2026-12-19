// Enhanced uses a canonical random prefix and a separate emitter sample.
// The bank stores the selection variates as well as the resolved emitter.
// This permits either fixed NEE connections or replay in a different grid.
bool ti_feature(uint flag){return (TI_RAW(1u).x&flag)!=0u;}
struct TiReceiver {
    uint2 pixel;
    uint2 face;
    float4 surface;
    float3 position;
};
TiReceiver ti_receiver(uint2 p){
    uint2 row=uint2(0,settings.region.y);
    TiReceiver r;
    r.pixel=p;
    r.face=uint2(TI_LOAD(receivers,p+row).xy);
    r.surface=TI_LOAD(receivers,p);
    r.position=TI_LOAD(receivers,p+3u*row).xyz;
    return r;
}
struct TiSample {
    TiLightWalk walk;
    float4 light;
    float2 choice;
    float correction;
    float count;
    float3 rgb;
    float variance;
    uint local_count;
    float tr;
};
TiSample ti_read_light(TiReceiver r,uint2 q){
    uint2 row=uint2(0,settings.region.y);
    float4 info=TI_LOAD(donors,q+2u*row);
    float4 data=TI_LOAD(donors,q+row);
    TiSample x=(TiSample)0;
    x.walk=ti_light_walk(r.position,r.surface.xyz,r.face,ti_unpack_seed(data),uint(data.z)>>16u,r.pixel);
    x.light=TI_LOAD(donors,q);
    x.count=info.z;
    x.variance=info.w;
    x.local_count=uint(data.w)>>16u;
#if !TI_COMPACT
    float4 replay=TI_LOAD(donors,q+TI_REPLAY_ROW*row);
    x.choice=replay.xy;
    x.correction=replay.z;
    if(any(q!=r.pixel) || TI_STAGE==1){
        // Replay the same uniform coordinates. Transform the generalized
        // inverse weight once, even if the donor already merged many draws.
        float weight;
        uint id=ti_light_select(x.walk.position,x.walk.normal,x.choice,weight);
        x.light.x=float(id+1u);
        x.light.w*=weight/x.correction;
        x.correction=weight;
    }
#endif
    return x;
}
// Write both outputs while the winner and its visibility are live.
// No final walk, secondary hit query or emitter visibility repeat.
void ti_publish_light(TiReceiver r,TiSample x,bool last){
    uint2 p=r.pixel,row=uint2(0,settings.region.y);
    TI_STORE(p,x.light);
    float2 key=ti_path_record(x.walk).xy+65536.0f*float2(x.walk.segments,x.local_count);
    TI_STORE(p+row,float4(ti_pack_normal(r.surface.xyz),r.surface.w,key));
    TI_STORE(p+2u*row,float4(float2(r.face),x.count,x.variance));
#if TI_PUBLIC_BANK
    TI_STORE(p+3u*row,float4(x.rgb,x.tr));
#endif
#if !TI_COMPACT
    TI_STORE(p+TI_REPLAY_ROW*row,float4(x.choice,x.correction,0));
#endif
    if(!last)return;
    float4 ray=0,source=0,proposal=0,end=0,path=0;
    if(x.light.w>0.0f && x.walk.density>0.0f){
        TiEmitterRay l=ti_replay(x.light,x.walk.position);
        if(l.distance_to_light>0.0f){
            ray=float4(l.direction,l.distance_to_light);
            source=float4(l.emission,TI_LOAD(emitters,ti_emitter_at(uint(x.light.x)-1u,4)).x);
            proposal=float4(x.light.w,l.density,l.cone,x.tr);
            end=float4(x.walk.position,float(x.walk.segments));
            path=float4(ti_path_record(x.walk).xy,x.walk.density,ti_length_probability());
            path.y+=65536.0f*float(x.walk.delta_mask);
        }
    }
    feedback_out[p]=ray;
    feedback_out[p+row]=source;
    feedback_out[p+2u*row]=proposal;
    feedback_out[p+3u*row]=end;
    feedback_out[p+4u*row]=path;
}

// A connection may be shared only if its area density and the inverse
// hemisphere density both meet the receiving camera's footprint threshold.
// The sampled triangle is an intermediate vertex, never the light itself.
bool ti_shareable(TiReceiver r,TiLightWalk w){
    if(w.segments==1u)return true;
#if TI_PREFIX==4
    // A delta chain is tied to its originating receiver. Partition both
    // estimators by the SAME replayed path before selecting the winner.
    // Locally generated specular paths retain their entire mass.
    return w.density>0 && w.delta_mask==0;
#elif TI_PREFIX!=1
    return w.density>0.0f;
#else
    if(w.density==0.0f)return false;
    float4 camera=asfloat(TI_RAW(2u));
    float3 v=camera.w==0.0f?camera.xyz:r.position-camera.xyz;
    float cosine=abs(dot(normalize(v),r.surface.xyz));
    float area=12.56637061436f*r.surface.w*r.surface.w/max(1e-6f,cosine);
    TiConfig c=settings;
    c.options.y=3u;
    c.features.x=uint(ti_feature(2u));
    float4 params=asfloat(TI_RAW(0u));
    c.rules=float4(0,params.y,params.x,0);
    return ti_connect(c,float4(w.connection,0),float4(w.forward_pdf,0.15915494309f,1,1),false,area,false,false);
#endif
}
// A normalized source-space statistic, independent of any material BSDF.
// Never feed the RGB reduction back into the representative's weight.
float3 ti_weighted_rgb(inout TiSample x){
    x.tr=0.0f;
    if(x.walk.transmission<=0.0f || x.light.w<=0.0f)return 0;
    TiEmitterRay r=ti_replay(x.light,x.walk.position);
    if(r.distance_to_light<=0.0f)return 0;
    float tr=ti_light_visibility(x.walk.position,x.walk.face,r);
    x.tr=x.walk.transmission*tr;
    return r.emission*(r.cone*x.tr*x.light.w);
}
TiSample ti_combine(TiReceiver r,TiSample a,TiSample b,uint draw,bool output_rgb){
    // Defensive, complementary MIS in the common sample space. Test each
    // key at the receiver, including the local key. Dropping only a failed
    // donor while reducing the local share would remove probability mass.
    float share=ti_donor_share(a.count,b.count,asfloat(TI_RAW(0u)).w);
#if TI_PREFIX==4 && TI_STAGE==1
    // Motion is a receiver property independent of either winner. Bound
    // temporal influence on rapid parallax without clipping radiance.
    float2 speed=TI_LOAD(receivers,r.pixel+uint2(0,2u*settings.region.y)).xy;
    share*=rsqrt(1+dot(speed,speed)*0.015625f);
#endif
    float local=ti_shareable(r,a.walk)?1.0f-share:1.0f;
    float other=ti_shareable(r,b.walk)?share:0.0f;
#if TI_STAGE == 1
    // Count every attempted temporal draw, even when neither key connects.
    // Otherwise the next frame's share is correlated with past success.
    a.count+=b.count;
#endif
    if(other==0.0f && local==1.0f){
        if(output_rgb)a.rgb=ti_weighted_rgb(a);
        return a;
    }
    float ta=ti_walk_target(a.light,a.walk),tb=ti_walk_target(b.light,b.walk);
    float left=local*ta*a.light.w,right=other*tb*b.light.w;
    float sum=left+right;
    bool take=right>0.0f && ti_replace(r.pixel,draw)*sum<right;
    TiSample x=a;
    if(take)x=b;
    x.light.w=sum>0?sum/(take?tb:ta):0;
    x.count=a.count;
    x.local_count=a.local_count;
    x.variance=a.variance;

    if(output_rgb){
        if(TI_PUBLIC_BANK && ti_feature(16u)){
            float3 lhs=0,rhs=0;
            if(local>0.0f)lhs=ti_weighted_rgb(a);
            if(other>0.0f)rhs=ti_weighted_rgb(b);
            x.tr=take?b.tr:a.tr;
            x.rgb=local*lhs+other*rhs;
        }
        else x.rgb=ti_weighted_rgb(x);
    }
    return x;
}
#if TI_STAGE==1
bool ti_history_match(TiReceiver r,int2 q){
    if(any(q<0)||any(q>=int2(settings.region.xy)))return false;
    uint2 row=uint2(0,settings.region.y);
    float4 info=TI_LOAD(donors,uint2(q)+2u*row);
    return info.z>0.0f && all(uint2(info.xy)==r.face) &&
        ti_compatible(r.surface,ti_unpack_surface(TI_LOAD(donors,uint2(q)+row)),uint2(r.face.x,uint(info.x)),float2(0.1f,0.9f));
}
bool ti_find_history(TiReceiver r,out uint2 donor){
    uint2 size=settings.region.xy;
    float4 mv=TI_LOAD(receivers,r.pixel+uint2(0,2u*size.y));
    int2 center=ti_previous(r.pixel,size,mv.xy);
    donor=uint2(center);
#if TI_PREFIX==4
    // A reprojection near a pixel corner can address two different
    // surfaces. Rank the compatible bilinear taps by geometry alone.
    if(all(center>=0)){
        float2 film=float2(r.pixel)+mv.xy;
        int2 base=int2(floor(film));
        float best=0;
        [unroll]for(uint i=0u;i<4u;i++){
            int2 q=base+int2(i&1u,i>>1u);
            if(!ti_history_match(r,q))continue;
            float4 old=ti_unpack_surface(TI_LOAD(donors,uint2(q)+uint2(0,size.y)));
            float2 d=saturate(1-abs(film-float2(q)));
            float rel=abs(old.w-r.surface.w)/max(1e-5f,abs(r.surface.w));
            float score=d.x*d.y*pow(saturate(dot(old.xyz,r.surface.xyz)),8.0f)/(1+32*rel);
            if(score>best){best=score;donor=uint2(q);}
        }
        if(best>0.05f)return true;
    }
#else
    if(ti_history_match(r,center))return true;
#endif
    if(!ti_feature(8u))return false;
    bool external=TI_RAW(1u).y!=0u;
    float2 alt=external?TI_LOAD(secondary_motion,r.pixel).xy:mv.zw;
    if(external || any(alt!=mv.xy)){
        int2 q=ti_previous(r.pixel,size,alt);
        donor=uint2(q);
        return ti_history_match(r,q);
    }
    // With one motion field, recover subpixel disocclusions only from
    // the nearest compatible tap. Do not fabricate a vector on a cut.
    if(any(center<0))return false;
    float best=4.0f;
    for(int y=-1;y<=1;y++)for(int x=-1;x<=1;x++){
        int2 q=center+int2(x,y);
        float2 d=float2(q)-float2(r.pixel)-mv.xy;
        float d2=dot(d,d);
        if(d2<best && ti_history_match(r,q)){best=d2;donor=uint2(q);}
    }
    return best<4.0f;
}
// Evaluate the duplication map lazily only at accepted history locations.
// The full seed identifies lineage even after many spatial transfers.
float ti_confidence_cap(uint2 q){
    float cap=float(settings.features.y);
    float alpha=asfloat(TI_RAW(0u)).z;
    if(alpha==0.0f || cap<=1.0f)return cap;
    uint2 row=uint2(0,settings.region.y);
    uint seed=ti_unpack_seed(TI_LOAD(donors,q+row));
    uint copies=0u;
    uint2 lo=max(q,8u)-8u,hi=min(settings.region.xy,q+9u);
    [loop]for(uint y=lo.y;y<hi.y;y++)[loop]for(uint x=lo.x;x<hi.x;x++){
        float4 other=TI_LOAD(donors,uint2(x,y)+row);
        if(other.z>=65536.0f && ti_unpack_seed(other)==seed)copies++;
    }
    return max(1.0f,floor(lerp(cap,1.0f,pow(float(copies-1u)/288.0f,alpha))));
}
TiSample ti_initial_light(TiReceiver r,TiAllocation b){
    TiMoments moments=(TiMoments)0;
    TiSample x=(TiSample)0;
    TiLightPool pool=(TiLightPool)0;
    for(uint i=0u;i<b.total;i++){
        uint index=settings.options.w+i;
        uint seed=ti_path_seed(r.pixel,index);
        float correction;
        uint segments=ti_allocate_length(b,i,seed,correction);
        TiLightWalk w=ti_light_walk(r.position,r.surface.xyz,r.face,seed,segments,r.pixel);
        float2 u=ti_light_random(r.pixel,settings.layout_info.x,index);
        float weight;
        uint id=ti_light_select(w.position,w.normal,u,weight);
        float2 uv=ti_light_random(r.pixel,settings.layout_info.y,index);
        float t=ti_light_offer(pool,float4(float(id+1u),uv,weight*correction),1.0f,w,ti_replace(r.pixel,i));
        if(b.mode==3u)ti_observe(moments,t*weight*correction);
        if(pool.state.handle==i+1u){x.choice=u;x.correction=weight;}
    }
    x.variance=ti_variation(moments);
    x.local_count=b.total;
    x.light=ti_finish(pool);
    x.walk=pool.walk;
    x.count=float(pool.state.count);
    return x;
}
#endif
