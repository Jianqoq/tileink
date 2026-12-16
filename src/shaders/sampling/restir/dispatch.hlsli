TiConfig c=settings;
    uint2 extent=c.region.xy;
#if TI_STAGE==4
    // Share a 24x24 tile including an eight-pixel halo. Out-of-bounds
    // threads still have to reach the barrier before they exit.
    int2 base=int2((p/8u)*8u)-8;
    for(uint t=lane;t<576u;t+=64u){
        int2 at=base+int2(t%24u,t/24u);
        float2 id=float2(-1,-1);
        if(all(at>=int2(0,0))&&all(at<int2(extent))){
            TiPool donor=ti_pool(src,uint2(at),extent.y);
            if(donor.record.x>0.0f)id=float2(donor.record.w,donor.color.w);
        }
        lineage[t]=id;
    }
    TI_BARRIER;
#endif
    if(any(p>=extent))return;
    uint i=p.y*extent.x+p.x;
#if TI_STAGE==0
    uint4 meta=TI_RAW(i*4u+2u);
    float area=TI_FLOAT(TI_RAW(i*4u+3u).x);
    TI_STORE(p,TI_F4(TI_RAW(i*4u)));
    TI_STORE(ti_plane(c,p,1u),float4(float(meta.x&65535u),float(meta.x>>16u),0,0));
    for(uint k=0u;k<c.region.z;k++){
        float4 value=TI_F4(TI_RAW(meta.y+2u*k));
        uint4 desc=TI_RAW(meta.y+2u*k+1u);
        float density=desc.z>0u?1.0f:0.0f;
        uint link=0u;
        if(c.options.y!=0u){
            for(uint j=0u;j<desc.z;j++){
                uint addr=desc.w+3u*j;
                float4 edge=TI_F4(TI_RAW(addr));
                float4 pdf=TI_F4(TI_RAW(addr+1u));
                bool last=j+1u==desc.z;
                if(!ti_connect(c,edge,pdf,TI_RAW(addr+2u).x!=0u,area,last,desc.y!=0u))continue;
                link=j+1u;
                density=edge.z/edge.x;
                if(c.options.y!=1u)density*=pdf.x*(last?1.0f:edge.w);
                break;
            }
        }
        TI_STORE(ti_plane(c,p,2u+2u*k),float4(value.xyz*value.w,density));
        TI_STORE(ti_plane(c,p,3u+2u*k),float4(desc.xyz,link));
    }
#elif TI_STAGE==1
    uint4 meta=TI_RAW(i*4u+2u);
    float n=float(meta.w),sum=0.0f;
    TiPool x;
    x.record=float4(0,n,0,0);
    x.color=float4(0,0,0,0);
    for(uint d=0u;d<meta.w;d++){
        uint4 proposal=TI_RAW(meta.z+d);
        if(proposal.x==0u)continue;
        float3 rgb=TI_LOAD(atlas,ti_plane(c,p,2u*proposal.x)).xyz;
        float target=ti_luma(rgb);
        float w=(1.0f/n)*target*(1.0f/TI_FLOAT(proposal.y));
        float total=sum+w;
        if(w>0.0f&&(sum==0.0f||ti_coin(c,p,8u,d)*total<w)){
            x.record=float4(float(proposal.x),n,target,float(i));
            x.color.xyz=rgb;
        }
        sum=total;
    }
    if(x.record.x>0.0f){
        x.record.z=sum/x.record.z;
        x.color.xyz*=x.record.z;
    }
    TI_WRITE(p,x);
#elif TI_STAGE==2
    TiPool x=ti_pool(src,p,extent.y);
    float4 motion=TI_F4(TI_RAW(i*4u+1u));
    int2 prev=ti_previous(p,extent,motion.xy);
    bool valid=ti_gate(c,atlas,old_atlas,p,prev);
    if(!valid&&c.features.z!=0u&&TI_RAW(i*4u+3u).y!=0u){
        prev=ti_previous(p,extent,motion.zw);
        valid=ti_gate(c,atlas,old_atlas,p,prev);
    }
    if(valid){
        uint2 q=uint2(prev);
        TiPool y=ti_pool(old_src,q,extent.y);
        float cap=float(c.options.w);
#if TI_EXTRA
        cap+=(1.0f-cap)*pow(TI_LOAD(dup_map,q).x,c.gates.z);
#endif
        y.record.y=min(y.record.y,cap*x.record.y);
        y.color.w=min(y.color.w+1.0f,16777216.0f);
        TiShift a=ti_shift(c,x,atlas,old_atlas,p,q);
        TiShift b=ti_shift(c,y,old_atlas,atlas,q,p);
        x=ti_pair(c,a,b,ti_coin(c,p,10u,0u));
    }
    TI_WRITE(p,x);
#elif TI_STAGE==3
#if TI_EXTRA
    int2 neighbor=ti_neighbor(c,p,i,deltas);
#else
    int2 neighbor=ti_neighbor(c,p,i);
#endif
    TiPool x=ti_pool(src,p,extent.y);
    if(any(neighbor!=int2(p))&&ti_gate(c,atlas,atlas,p,neighbor)){
        uint2 q=uint2(neighbor);
#if TI_EXTRA
        if(q.y*extent.x+q.x<i)return;
#endif
        TiPool y=ti_pool(src,q,extent.y);
        TiShift a=ti_shift(c,x,atlas,atlas,p,q);
        TiShift b=ti_shift(c,y,atlas,atlas,q,p);
        x=ti_pair(c,a,b,ti_coin(c,p,9u,0u));
#if TI_EXTRA
        y=ti_pair(c,b,a,ti_coin(c,q,9u,0u));
        TI_WRITE(q,y);
#endif
    }
    TI_WRITE(p,x);
#else
    uint first=(p.y%8u)*24u+(p.x%8u);
    float2 me=lineage[first+200u];
    float count=0.0f;
    if(me.x>=0.0f){
        for(uint y=0u;y<17u;y++)
            for(uint x=0u;x<17u;x++)
                count+=all(lineage[first+y*24u+x]==me)?1.0f:0.0f;
        count-=1.0f;
    }
    TI_STORE(p,float4(count/288.0f,0,0,0));
#endif
}
