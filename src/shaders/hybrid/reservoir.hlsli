// Each draw keeps a canonical light key and a unit-square sample. Its
// response includes the area-to-solid-angle change at its own receiver.
// Never reuse direction, visibility, or a PDF from a neighboring surface.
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
float hy_target(HySurface m,float3 pos,float3 eye,float4 sample_data) {
    if(!(sample_data.x>=1 && sample_data.x<=float(settings.region.z)))return 0;
    TiEmitterRay r=ti_replay(sample_data,pos);
    // A light below this receiver's horizon can illuminate its neighbor.
    // Keep positive support for all canonical draws during resampling.
    // Only the final evaluated radiance, never this floor, reaches the film.
    return max(1e-8f,ti_luma(hy_evaluate(m,eye,r)));
}
void hy_merge(inout HyPool pool,HySurface m,float3 pos,float3 eye,float4 draw,float count,inout uint seed) {
    float target=hy_target(m,pos,eye,draw);
    hy_offer(pool,draw.xyz,target,draw.w,count,hy_next(seed));
}
#if HY_INIT
void hy_init(uint2 p) {
    HyPool pool=(HyPool)0;
    uint seed=hy_seed(p,0xf1e4b7u);
    HySurface m=hy_load(gbuf,p);
    float prevCount=0;
    if(m.live>0 && settings.region.z>0u) {
        float3 pos=TI_LOAD(receivers,hy_plane(p,3)).xyz;
        float3 eye=normalize(HY_CAMERA-pos);
        [loop]for(uint i=0;i<settings.features.x;i++) {
            float4 draw=ti_propose(p,pos,m.n,i);
            hy_merge(pool,m,pos,eye,draw,1,seed);
        }
        float2 prevPixel=float2(p)+TI_LOAD(receivers,hy_plane(p,2)).xy;
        if(HY_HISTORY && settings.features.y>0u && hy_inside(prevPixel)) {
            uint2 at=uint2(floor(prevPixel+0.5f));
            HySurface old=hy_load(previous_g,at);
            float expected=hy_project(16u,pos).w;
            // Conservative rejection at disocclusions and motion-ID changes.
            if(m.slot==old.slot && old.row==m.row && old.live>0 && dot(m.n,old.n)>0.94f &&
                abs(m.rough-old.rough)<0.08f && expected>0 &&
                abs(old.depth-expected)<max(0.001f,0.02f*expected)) {
                float4 prior=TI_LOAD(previous_di,at);
                prevCount=clamp(TI_LOAD(previous_di,hy_plane(at,1)).x,0,float(settings.features.x*settings.features.y));
                hy_merge(pool,m,pos,eye,prior,prevCount,seed);
            }
        }
    }
    TI_STORE(p,hy_finish(pool));
    TI_STORE(hy_plane(p,1),float4(pool.count,prevCount,0,0));
}
#endif
#if HY_SPATIAL
void hy_spatial(uint2 p) {
    HyPool pool=(HyPool)0;
    uint seed=hy_seed(p,0xf4c6a2u);
    HySurface m=hy_load(gbuf,p);
    float4 meta=TI_LOAD(current_di,hy_plane(p,1));
    float neighbors=0;
    if(meta.x>0) {
        float3 pos=TI_LOAD(receivers,hy_plane(p,3)).xyz;
        float3 eye=normalize(HY_CAMERA-pos);
        hy_merge(pool,m,pos,eye,TI_LOAD(current_di,p),meta.x,seed);
        float radius=asfloat(TI_RAW(0u).y);
        float phi=hy_next(seed);
        [loop]for(uint i=0;i<settings.features.z && radius>0;i++) {
            float s,c;
            sincos((phi+float(i)*0.618033989f)*2*HY_PI,s,c);
            int2 q=int2(p)+int2(round(float2(s,c)*radius*sqrt((i+0.5f)/settings.features.z)));
            if(any(q<0)||any(q>=int2(HY_SIZE))||all(q==int2(p)))continue;
            HySurface near=hy_load(gbuf,uint2(q));
            if(near.live==0 || abs(near.depth-m.depth)>max(0.001f,m.depth*0.02f) ||
                dot(m.n,near.n)<0.94f || abs(m.rough-near.rough)>0.1f ||
                abs(near.metal-m.metal)>0.1f || abs(near.transmit-m.transmit)>0.1f)continue;
            float count=TI_LOAD(current_di,hy_plane(uint2(q),1)).x;
            hy_merge(pool,m,pos,eye,TI_LOAD(current_di,q),count,seed);
            neighbors+=1;
        }
    }
    TI_STORE(p,hy_finish(pool));
    TI_STORE(hy_plane(p,1),float4(pool.count,meta.y,neighbors,0));
}
#endif
#if HY_DIRECT
void hy_direct(uint2 p) {
    HySurface m=hy_load(gbuf,p);
    float3 rgb=0;
    float3 diffuse=0;
    float distance=HY_INF;
    float3 key=0;
    HyShadow shadow;
    shadow.visible=1; shadow.distance=0;
    if(m.live>0) {
        float3 pos=TI_LOAD(receivers,hy_plane(p,3)).xyz;
        float3 eye=normalize(HY_CAMERA-pos);
        uint2 id=uint2(TI_LOAD(receivers,hy_plane(p,1)).xy);
        if(any(HY_RADIANCE>0)) {
            uint seed=hy_seed(p,0xfd42a31u);
            float3 d=hy_sun_direction(hy_draw(seed));
            key=hy_response(m,eye,d)*HY_RADIANCE;
            if(any(key>0))shadow=hy_shadow(pos,d,id);
        }
        float4 sample_data=TI_LOAD(current_di,p);
        if(sample_data.w>0 && sample_data.x>=1 && sample_data.x<=float(settings.region.z)) {
            TiEmitterRay r=ti_replay(sample_data,pos);
            float3 c=hy_evaluate(m,eye,r);
            // Only the final, re-evaluated connection queries visibility.
            if(any(c>0)) {
                float weight=sample_data.w*ti_light_visibility(pos,id,r);
                // Evaluate at unit diffuse reflectance. Even a zero channel in
                // a colored texture must not contaminate its neighbors.
                float3 albedo=hy_diffuse(m);
                if(HY_FILTER_DIFFUSE && any(albedo>0)) {
                    HySurface unit=m;
                    unit.color=1; unit.metal=0; unit.transmit=0;
                    float3 light=hy_response(unit,eye,r.direction,false)*hy_incident(r);
                    c=max(0,c-light*albedo);
                    diffuse=light*weight;
                    distance=r.distance_to_light;
                }
                rgb=c*weight;
            }
        }
    } else if(m.depth<=0) {
        float2 xy=(float2(p)+0.5f)/float2(HY_SIZE)*float2(2,-2)+float2(-1,1);
        float4 z=ti_unproject(float4(xy,1,0));
        rgb=hy_sky(normalize(z.xyz-HY_CAMERA*z.w));
    }
    TI_STORE(p,float4(hy_clean(rgb),shadow.visible));
    TI_STORE(hy_plane(p,1),float4(hy_clean(key),shadow.distance));
    if(HY_FILTER_DIFFUSE)TI_STORE(hy_plane(p,2),float4(hy_clean(diffuse),distance));
}
#endif
