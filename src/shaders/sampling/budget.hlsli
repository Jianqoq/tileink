// Every lane reaches all barriers, including padded lanes. Internal nodes
// conserve integer counts even for heavily skewed priorities.
    bool live=all(p<settings.limits.xy);
    float4 obs=float4(0.0f,0.0f,0.0f,0.0f);
    if(live){
#if TI_HISTORY
#if TI_FIELD
        float4 motion=TI_MOTION;
#else
        float4 motion=settings.motion;
#endif
        int2 q=ti_previous(p,settings.limits.xy,motion.xy);
        if(q.x>=0 && motion.w>0.0f){
            float4 old=TI_PREV(q);
            obs=ti_history(TI_OBS(q).xyz,old.yz,old.w>=0.0f);
        }else{
            // Mark holes. A newly exposed surface has no old moments.
            obs.w=-1.0f;
        }
#else
        obs=TI_OBS(p);
#endif
    }
    float score=sqrt(max(obs.y,0.0f))+settings.params.y*abs(obs.w);
    float weight=isfinite(score)?max(score,settings.params.x):settings.params.x;
    if(obs.w<0.0f)weight=max(1.0f,settings.params.x);
    tree[64u+lane]=live?float2(weight,1.0f):float2(0.0f,0.0f);
    for(uint n=32u;n>0u;n>>=1u){
        TI_SYNC;
        uint id=n+lane;
        if(lane<n)tree[id]=tree[2u*id]+tree[2u*id+1u];
    }
    if(lane==0u){
#if TI_CONTROL
        uint target=clamp(uint(TI_TARGET),settings.limits.z,settings.limits.w);
#else
        uint target=uint(settings.params.z);
#endif
        counts[1]=target*uint(tree[1].y);
    }
    for(uint n=1u;n<64u;n<<=1u){
        TI_SYNC;
        if(lane<n){
            uint id=n+lane;
            uint total=counts[id];
            float2 left=tree[2u*id];
            uint m=uint(left.y),k=uint(tree[2u*id+1u].y);
            uint low=max(m*settings.limits.z,total-min(total,k*settings.limits.w));
            uint high=min(m*settings.limits.w,total-k*settings.limits.z);
            float share=tree[id].x>0.0f?left.x/tree[id].x:0.0f;
            // The reciprocal on a GPU can round 0.5 down by one ULP.
            // Break an exact tie with integer arithmetic on both backends.
            uint desired=left.x==tree[2u*id+1u].x?(total+1u)>>1u:uint(float(total)*share+0.5f);
            uint split=clamp(desired,low,high);
            counts[2u*id]=split;
            counts[2u*id+1u]=total-split;
        }
    }
    TI_SYNC;
    if(live){TI_OUT(float4(float(counts[lane+64u]),obs.x,obs.y,obs.w));}
}
