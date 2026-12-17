#define TI_GEOMETRY_EVAL 1
// Geometry-only transport. Each uniform replay key is measured against
// normalized key space. A sample is a connectivity test, never radiance.
uint2 ti_select_anchor(TiConfig cfg,uint key,uint depth){
#if TI_GEOMETRY_POOL
    uint lo=cfg.anchors.x,hi=cfg.anchors.y,total=cfg.anchors.z,threshold=cfg.anchors.w;
#else
    // Standalone callbacks have only the public scene header.
    uint2 header=uint2(ti_table(objects,0u).xy);
    uint lo=0u,hi=header.x-1u,total=header.y,threshold=(0u-total)%total;
#endif
    // Full-word rejection avoids FP32 holes and unequal modulo bins.
    TiAddress addr=ti_address(cfg.options.x,uint2(key,0u),0u,0u,5u,depth,0u,0u);
    uint r=ti_words(addr,0u,false).x;
    [loop]for(uint i=1u;r<threshold;i++)r=ti_pcg(addr.point_key+i);
    uint k=r%total;
    // One owner needs no dependent table reads, even with many triangles.
    if(lo==hi)return uint2(lo,k);
    // Empty slots between owners have equal prefixes and are skipped.
    while(lo<hi){
        uint mid=(lo+hi)>>1u;
        if(k<uint(ti_table(objects,1u+5u*mid).z))hi=mid;
        else lo=mid+1u;
    }
    uint3 range=uint3(ti_table(objects,1u+5u*lo).xyz);
    uint prim=k-(range.z-range.y);
    return uint2(lo,prim);
}

// Reconstruct the sampled point from the exact primitive and key. Never
// reuse the previous line of sight, coverage or transformed position.
float3 ti_anchor(uint2 id,float3 u,out float coverage){
    uint lo=id.x,prim=id.y;
    float3 a,e,f;
    ti_triangle_edges(lo,prim,a,e,f);
    float s=sqrt(u.y);
    coverage=ti_coverage(lo,prim,float2(s*(1-u.z),s*u.z),false);
    return a+s*lerp(e,f,u.z);
}

TiCandidate ti_propose(TiConfig c,TI_IMAGE image,uint2 p,float4 entry,uint draw){
    TiCandidate x=ti_discrete(entry);
    float4 receiver=TI_LOAD(image,p+uint2(0,3u*c.region.y));
    x.proxy=receiver.w;
    return x;
}

// Instance, primitive, and barycentrics fit in four words and identify
// the exact source face even after wave compaction.
float3 ti_replay_position(float4 state){
    float3 a,e,f;
    ti_triangle_edges(uint(state.x),uint(state.y),a,e,f);
    return a+(e*state.z+f*state.w);
}

TiReplay ti_trace(TiConfig c,TI_IMAGE image,uint2 p,uint key,uint depth,float3 u,float4 prior){
    TiReplay r;
    float3 a=depth==0u?TI_LOAD(image,p+uint2(0,3u*c.region.y)).xyz:ti_replay_position(prior);
    // Uniform directions avoid any dependence on a material or light model.
    float z=2.0f*u.x-1.0f;
    float radius=sqrt(max(0.0f,1.0f-z*z));
    float phi=6.28318530718f*u.y;
    float3 dir=float3(radius*cos(phi),radius*sin(phi),z);
    TiHit h;
    uint2 source=uint2(depth==0u?TI_LOAD(image,p+uint2(0,c.region.y)).xy:prior.xy);
    r.alive=ti_closest_from(a,dir,0.0f,3.402823466e+38f,255u,source,h);
    r.state=float4(h.obj,h.prim,h.uv);
    return r;
}

float ti_segment(float3 origin,uint2 source,uint2 endpoint,float3 u){
    float coverage;
    float3 target=ti_anchor(endpoint,u,coverage);
    return coverage>0.0f?coverage*ti_transmittance(origin,target-origin,0.0f,1.0f,source,endpoint,255u):0.0f;
}

// A face ID can be reused, a visibility result cannot. Reconstruct both
// ends in the current geometry and trace only the missing final segment.
TiPath ti_finish(TiConfig c,TI_IMAGE image,uint2 p,uint key,uint edges,float4 state,uint2 endpoint){
    float3 origin=edges==1u?TI_LOAD(image,p+uint2(0,3u*c.region.y)).xyz:ti_replay_position(state);
    uint2 source=uint2(edges==1u?TI_LOAD(image,p+uint2(0,c.region.y)).xy:state.xy);
    float t=ti_segment(origin,source,endpoint,ti_variates(c,key,edges));
    TiPath v=ti_path(float3(1,1,1),t,edges,true,edges);
    v.sig.w=float(edges);
#if TI_GEOMETRY_POOL
    v.endpoint=endpoint;
#endif
    return v;
}

// Generate a new path or revalidate a reservoir after an occluder edit.
// Failed prefixes need neither endpoint selection nor a visibility ray.
TiPath ti_walk(TiConfig c,TI_IMAGE image,uint2 p,uint key,uint edges,uint prefix,float4 state,bool reuse,uint2 endpoint){
    for(uint depth=prefix;depth+1u<edges;depth++){
        TiReplay r=ti_trace(c,image,p,key,depth,ti_variates(c,key,depth),state);
        if(!r.alive){
            TiPath miss=ti_path(float3(1,1,1),0.0f,edges,true,edges);
            miss.sig.w=float(edges);
            return miss;
        }
        state=r.state;
    }
    if(!reuse)endpoint=ti_select_anchor(c,key,edges);
    return ti_finish(c,image,p,key,edges,state,endpoint);
}

TiPath ti_evaluate(TiConfig c,TI_IMAGE image,uint2 p,uint key,uint prefix,float4 state){
    uint edges=TI_SEGMENTS;
    if(c.options.y==3u)edges=1u+ti_pcg(key)%TI_SEGMENTS;
    return ti_walk(c,image,p,key,edges,prefix,state,false,uint2(0,0));
}
