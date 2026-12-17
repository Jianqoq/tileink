// Two buckets share one allocation, growing in opposite directions.
// Each nonempty bucket starts at a group boundary, even for a partial tile.
#if !TI_SHADOW_ONLY && (!TI_COMPACT || TI_ALLOCATE)
void ti_enqueue(uint index,bool boundary){
    uint before;
    next_queue.InterlockedAdd(boundary?4u:0u,1u,before);
    uint offset=boundary?settings.region.x*settings.region.y-1u-before:before;
    next_queue.Store(16+4*offset,index);
    if((before&63u)==0u){
        uint block;
        next_queue.InterlockedAdd(8,1,block);
        launch.InterlockedMax(0,min(4096u,block+1u));
        launch.InterlockedMax(4,1u+block/4096u);
    }
}
#endif
#if !TI_COMPACT || !TI_ALLOCATE
#if TI_COMPACT
#define worklist next_queue
#endif
bool ti_pop(inout uint2 p,uint lane){
    uint3 info=worklist.Load3(0);
    uint group=p.x/8+(p.y/8)*4096u;
    if(group>=info.z)return false;
    uint ordinary=(info.x+63u)/64u;
    bool boundary=group>=ordinary;
    uint job=(boundary?group-ordinary:group)*64u+lane;
    if(job>=(boundary?info.y:info.x))return false;
    if(boundary)job=settings.region.x*settings.region.y-1u-job;
    uint index=worklist.Load(16+job*4);
    p=uint2(index%settings.region.x,index/settings.region.x);
    return true;
}
#if TI_COMPACT
#undef worklist
#endif
#endif
