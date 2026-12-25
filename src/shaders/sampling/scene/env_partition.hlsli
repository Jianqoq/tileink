// A node is (x, y, side, link). Keep the old node when splitting it:
// each set of four consecutive children is one inverse lookup record.
// Coarse roots and their descendants use disjoint ranges of records.
bool coarse=settings.options.x==1u;
uint root=p.x/8u;
uint initial=coarse?16u:1u;
uint splits=coarse?TI_ENV_ROOT_SPLITS:TI_ENV_LOCAL_SPLITS;
uint internalBase=4u+(coarse?0u:TI_ENV_ROOT_SPLITS+root*TI_ENV_LOCAL_SPLITS);
uint limit=coarse?TI_ENV_SIDE/8u:TI_ENV_SIDE;
if(lane<initial){
    uint3 cell=uint3(lane%4u,lane/4u,4u);
    if(!coarse)cell=uint3(dst[uint2(root*TI_ENV_LEAVES,1u)].xyz);
    nodes[lane]=uint4(cell,0);
}
TI_BARRIER;
for(uint k=0u;k<splits;k++){
    uint count=initial+4u*k;
    uint added=k==0u?initial:4u;
    if(lane<added){
        uint j=count-added+lane;
        uint3 v=nodes[j].xyz;
        float power=TI_LOAD(pyramid,ti_env_origin(v.z)+v.xy).w;
        priority[j]=v.z<limit?power/float(v.z*v.z):-1.0f;
    }
    TI_BARRIER;
    if(lane==0u){
        uint best=0u;
        for(uint i=1u;i<count;i++)if(priority[i]>priority[best])best=i;
        priority[best]=-1.0f;
        nodes[best].w=TI_ENV_COUNT+internalBase+k;
        selected=best;
    }
    TI_BARRIER;
    if(lane<4u){
        uint3 v=nodes[selected].xyz*2u;
        nodes[count+lane]=uint4(v.xy+uint2(lane&1u,lane>>1u),v.z,0);
    }
    TI_BARRIER;
}
uint lengthNodes=initial+4u*splits;
if(lane==0u){
    uint index=0u;
    for(uint i=0u;i<lengthNodes;i++){
        if(nodes[i].w!=0u)continue;
        // Every coarse leaf is split at least once by the next group.
        nodes[i].w=coarse?TI_ENV_COUNT+4u+TI_ENV_ROOT_SPLITS+index*TI_ENV_LOCAL_SPLITS:
                          root*TI_ENV_LEAVES+index;
        index++;
    }
}
TI_BARRIER;
for(uint i=lane;i<lengthNodes;i+=64u){
    uint4 v=nodes[i];
    if(coarse){
        // Only leaves point into the second pass.
        if(v.w>=TI_ENV_COUNT+4u+TI_ENV_ROOT_SPLITS){
            uint next=(v.w-TI_ENV_COUNT-4u-TI_ENV_ROOT_SPLITS)/TI_ENV_LOCAL_SPLITS;
            TI_STORE(uint2(next*TI_ENV_LEAVES,1u),float4(v.xyz,0));
        }
    }else if(v.w<TI_ENV_COUNT){
        float4 average=TI_LOAD(pyramid,ti_env_origin(v.z)+v.xy);
        float pitch=1.0f/float(v.z);
        float pdf=float(v.z*v.z)*0.0795774715459477f;
        TI_STORE(uint2(v.w,0),average);
        TI_STORE(uint2(v.w,1),float4(float2(v.xy)*pitch,pitch,pdf));
        if(v.w>=4u+TI_ENV_ROOT_SPLITS+settings.options.x*TI_ENV_LOCAL_SPLITS)
            TI_STORE(uint2(v.w,2),float4(0,0,0,0));
    }
}
if(lane<splits+(coarse?4u:0u)){
    uint start=coarse?lane*4u:1u+lane*4u;
    uint link=coarse?lane:internalBase+lane;
    TI_STORE(uint2(link,2u),float4(nodes[start].w,nodes[start+1u].w,nodes[start+2u].w,nodes[start+3u].w));
}
}
