
#if STAGE_clear_cache
void clear_cache(uint2 p){
    uint off=task_h(p)*16u;
    if(off<RC_STORAGE.x)frame_grid.Store4(off,0);
    if(off<RC_STORAGE.y)path_state.Store4(off,0);
}
#else
// An immutable owner is the compare/exchange payload, so another lane can
// compare the key immediately. There is no producer spinlock inside a wave.
uint reserve_h(uint layer,uint tag,uint count,out uint ray){
    int3 cell;uint lod;
    owner_key(tag,layer,cell,lod);
    uint4 desc=level_info(layer);
    uint hash=hash_cell(cell,lod);
    uint entries=desc.x*4u;
    ray=0;
    [loop]for(uint step=0;step<entries;++step){
        uint bucket=desc.w+16u*((hash+step)&(entries-1u));
        // A full descriptor list must not turn subsequent misses into a
        // scan of every bucket in an overcommitted frame.
        if(path_state.Load(number_at(layer))>=desc.x && path_state.Load(bucket)==0)break;
        uint winner;
        path_state.InterlockedCompareExchange(bucket,0u,tag,winner);
        if(winner==0){
            uint id;
            path_state.InterlockedAdd(number_at(layer),1u,id);
            if(id<desc.x){
                path_state.Store(bucket+4u,id+1u);
                frame_grid.Store4(descriptor_at(layer,id),uint4(tag,0,0,bucket));
            }
        }else if(!same_cell(winner,cell,lod,layer)){
            continue;
        }
        path_state.InterlockedAdd(bucket+8u,count,ray);
        return bucket;
    }
    return NO_PROBE;
}
#if STAGE_seed_cache
void seed_cache(uint2 p){
    uint2 ticket=uint2(NO_PROBE,0);
    float4 pos=position_h(p);
    if(pos.w!=0){
        SurfaceH m=surface_h(p);
        if(any(diffuse_h(m,toward_eye(pos.xyz))>0)){
            uint uid=pixel_index(p)+1u;
            uint rank;
            ticket.x=reserve_h(0u,uid,1u,rank);
            ticket.y=rank;
            if(scales_h(pos.xyz,geom_h(p)).blend>0){
                // Reuse the same traced ray across the overlap, without
                // counting the sample twice in the ray sequence.
                reserve_h(0u,uid|0x80000000u,0u,rank);
            }
        }
    }
    path_state.Store2(ticket_at(p),ticket);
}
#endif
#if STAGE_count_rays
void count_rays(uint2 p){
    uint level=RC_LEVEL;
    uint slot=task_h(p);
    if(slot>=min(level_info(level).x,path_state.Load(number_at(level))))return;
    uint loc=descriptor_at(level,slot);
    uint4 probe=frame_grid.Load4(loc);
    uint count=path_state.Load(probe.w+8u);
    uint parent=NO_PROBE;
    if(level+1u<RC_COUNT){
        uint unused;
        parent=reserve_h(level+1u,probe.x,count,unused);
    }
    frame_grid.Store4(loc,uint4(probe.x,count,0,parent));
}
#endif
#if STAGE_prefix_rays
void prefix_rays(uint2 p){
    uint level=RC_LEVEL;
    uint slot=task_h(p);
    if(slot>=min(level_info(level).x,path_state.Load(number_at(level))))return;
    uint loc=descriptor_at(level,slot);
    uint4 probe=frame_grid.Load4(loc);
    uint parent=physical(probe.w);
    uint first;
    if(parent==NO_PROBE)path_state.InterlockedAdd(0u,probe.y,first);
    else frame_grid.InterlockedAdd(descriptor_at(level+1u,parent)+8u,probe.y,first);
    // Separate the mutable child cursor from the start of this interval.
    // After allocation the per-probe count is dead. Retain the actual
    // parent link for deposit, including a missing parent at capacity.
    frame_grid.Store3(loc+4u,uint3(parent,first,first));
}
#endif
#endif
