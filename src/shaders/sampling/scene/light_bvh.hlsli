// Bound the receiver cosine over the cluster sphere. Inside a cluster
// the squared radius keeps a centroid at the receiver from dominating.
float ti_node_score(uint node,float3 pos,float3 n){
    float4 upper=TI_LOAD(light_tree,ti_node_at(node,1));
    float score=upper.w;
#if !TI_DISTANT
    float4 lower=TI_LOAD(light_tree,ti_node_at(node,0));
    if(lower.w>0.0f){
        float3 delta=0.5f*lower.xyz+0.5f*upper.xyz-pos;
        float3 extent=0.5f*upper.xyz-0.5f*lower.xyz;
        float d=length(delta), radius=length(extent);
        float cosine=d>radius?saturate((dot(n,delta)+radius)/max(d-radius,1e-12f)):1.0f;
        // A zero axis is an isotropic or two-sided scattering event.
        float factor=any(n!=0)?cosine:1.0f;
        if(node>=settings.layout_info.w){
            uint key=uint(TI_LOAD(light_tree,ti_node_at(node,2)).x)-1u;
            uint kind=uint(TI_LOAD(emitters,ti_emitter_at(key,0)).w);
            if(kind>=2u){
                TiEmitterRay r=ti_light_ray(key,kind,pos,0,false);
                if(kind==2u)factor*=r.cone;
                else if(r.distance_to_light<=0.0f)factor=0.0f;
            }
        }
        score+=lower.w*factor/(12.56637061f*max(max(d*d,radius*radius),1e-10f));
    }else
#endif
    if(node>=settings.layout_info.w && score>0.0f){
        uint key=uint(TI_LOAD(light_tree,ti_node_at(node,2)).x)-1u;
#if TI_ORDERED_MATH
        if(any(n!=0) && TI_LOAD(emitters,ti_emitter_at(key,0)).w==0.0f)score*=saturate(ti_rg_incidence(n,-TI_LOAD(emitters,ti_emitter_at(key,1)).xyz));
#else
        if(any(n!=0) && TI_LOAD(emitters,ti_emitter_at(key,0)).w==0.0f)score*=saturate(dot(n,-TI_LOAD(emitters,ti_emitter_at(key,1)).xyz));
#endif
    }
    return score;
}

// Mix a small uniform component over live leaves to retain support
// even when the geometric proxy predicts zero. Walk its path as well
// to evaluate the full mixture PDF for either choice.
uint ti_walk_bvh(float3 pos,float3 n,float2 u,uint known,out float weight){
    const float defense=0.05f;
#if TI_LIGHT_PAIR
    const uint count=2;
#else
    uint count=settings.region.z;
#endif
    uint ordinal=min(uint(u.y*float(count)),count-1u);
    if(known!=~0u)ordinal=known;
    uint node=1u,first=0u,width=settings.layout_info.w;
#if TI_LIGHT_PAIR
    width=2u;
#endif
    float mass=1.0f,xi=u.y;
    while(width>1u){
        width>>=1u;
        node*=2u;
        if(first+width>=count)continue;
        float a=ti_node_score(node,pos,n);
        float b=ti_node_score(node+1u,pos,n);
        // Evaluate both masses directly. 1-left loses the probability
        // of a nearly empty right subtree at large light counts.
        float2 support=float2(width,min(count-first-width,width));
        float2 split=(a+b)>0.0f?float2(a,b)/(a+b):support/(support.x+support.y);
        bool take_left=(known!=~0u||u.x<defense)?ordinal<first+width:xi<split.x;
        float branch=take_left?split.x:split.y;
        mass*=branch;
        if(!take_left){ node++; first+=width; xi-=split.x; }
        if(known==~0u && u.x>=defense)xi=min(xi/branch,0.99999994f);
    }
    weight=rcp((1.0f-defense)*mass+defense/float(count));
    return uint(TI_LOAD(light_tree,ti_node_at(node,2)).x)-1u;
}
uint ti_light_bvh(float3 pos,float3 n,float2 u,out float weight){
#if TI_NEE_AT
    return ti_at_draw(u,weight);
#else
    return ti_walk_bvh(pos,n,u,~0u,weight);
#endif
}
#if TI_INTEGRATE
float ti_source_mass(uint key,float3 pos,float3 n){
#if TI_SINGLE_LIGHT
    // Keep MIS symmetric with ti_propose. The sole emitter has unit mass.
    return 1;
#else
    if(TI_RAW(17).x==0u||settings.region.z<=1u)return 1;
#if TI_NEE_AT
    return ti_at_mass(key);
#else
    uint leaf=uint(TI_LOAD(light_tree,ti_node_at(settings.layout_info.w+key,2)).y);
    float inverse;
    ti_walk_bvh(pos,n,0,leaf,inverse);
    return rcp(inverse);
#endif
#endif
}
#endif
