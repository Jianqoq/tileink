uint2 size=settings.region.xy;
#if TI_MODE==2
    // Partition the small and large worklists into opposite ends of ids.
    // Only one lane mutates them. Loads and stores are cooperative.
    uint n=size.x;
    for(uint i=lane;i<n;i+=64u){
        float w=TI_LOAD(weights,uint2(i,0)).x;
        bins[i]=w>=0.0f&&isfinite(w)?w:-1.0f;
        links[i]=i;
    }
    TI_BARRIER;
    if(lane==0u){
        float sum=0.0f;
        bool valid=true;
        for(uint i=0u;i<n;i++){sum+=bins[i];valid=valid&&bins[i]>=0.0f;}
        valid=valid&&sum>0.0f&&isfinite(sum);
        uint low=0u,high=n;
        for(uint i=0u;i<n;i++){
            bins[i]=valid?bins[i]/sum*float(n):0.0f;
            if(bins[i]<1.0f)ids[low++]=i;else ids[--high]=i;
        }
        while(low>0u&&high<n){
            uint a=ids[--low],b=ids[high++];
            links[a]=b;
            bins[b]-=1.0f-bins[a];
            if(bins[b]<1.0f)ids[low++]=b;else ids[--high]=b;
        }
        // All unused stack entries are free after construction.
        ids[0]=TI_BITCAST(valid?sum:0.0f);
    }
    TI_BARRIER;
    float total=TI_FLOAT(ids[0]);
    for(uint i=lane;i<n;i+=64u){
        float pmf=total>0.0f?TI_LOAD(weights,uint2(i,0)).x/total:0.0f;
        TI_STORE(uint2(i,0),float4(links[i]==i?1.0f:bins[i],float(links[i]),pmf,total>0.0f&&(pmf>=1.17549435e-38f||TI_LOAD(weights,uint2(i,0)).x==0.0f)?1.0f:-1.0f));
    }
#else
    if(any(p>=settings.options.xy))return;
#if TI_MODE==1
    float4 end=TI_LOAD(marginal,uint2(size.y-1u,0u));
#else
    float4 end=TI_LOAD(weights,size-1u);
#endif
    float4 result=float4(0,0,0,-1);
    if(end.w==0.0f&&end.y>0.0f&&isfinite(end.y)){
#if TI_MODE==3
        uint id=p.x+p.y*settings.options.x;
        float4 box=float4(0,0,1,1);
        for(uint i=settings.options.z;i>0u;i--){
            float2 wh=(box.zw-box.xy)*float2(size);
            uint axis=wh.x>wh.y?0u:1u;
            float lo=box[axis],hi=box[axis+2u];
            float half_mass=0.5f*ti_rect(weights,size,box);
            for(uint j=0u;j<48u;j++){
                float mid=(lo+hi)*0.5f;
                if(mid==lo||mid==hi)break;
                float4 part=box;part[axis+2u]=mid;
                if(ti_rect(weights,size,part)<half_mass)lo=mid;else hi=mid;
            }
            float split=(lo+hi)*0.5f;
            if(half_mass<=0.0f||split<=box[axis]||split>=box[axis+2u]){box.w=-1.0f;break;}
            box[axis+(((id>>(i-1u))&1u)!=0u?0u:2u)]=split;
        }
        float area=(box.z-box.x)*(box.w-box.y);
        if(area<1.17549435e-38f)box.w=-1.0f;
        result=box;
#else
#if TI_MODE==1
        float4 row=TI_LOAD(marginal,uint2(p.y,0u));
        float before=p.y>0u?TI_LOAD(marginal,uint2(p.y-1u,0u)).y:0.0f;
#else
        float4 row=TI_LOAD(weights,uint2(size.x-1u,p.y));
        float before=0.0f;
#endif
        float4 cell=TI_LOAD(weights,p);
        float prev=p.x>0u?TI_LOAD(weights,p-uint2(1,0)).x:0.0f;
        float x=row.x>0.0f?cell.x/row.x:0.0f;
        float y=row.y/end.y;
        float pmf=row.x>0.0f?(x-prev/row.x)*(y-before/end.y):0.0f;
        result=float4(x,y,pmf,pmf<0.0f||(cell.z>0.0f&&pmf<1.17549435e-38f)?-1.0f:1.0f);
#endif
    }
    TI_STORE(p,result);
#endif
}
