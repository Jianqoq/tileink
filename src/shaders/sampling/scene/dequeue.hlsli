uint4 info=worklist.Load4(0);
    if(info.w!=0){
    uint block=p.x/8+(p.y/8)*info.w;
    bool far_class=block>=info.z;
    uint job=(far_class?block-info.z:block)*64+lane;
    if(job>=(far_class?info.y:info.x))return;
    if(far_class)job=settings.region.x*settings.region.y-1-job;
    uint index=worklist.Load(16+job*4);
    p=uint2(index%settings.region.x,index/settings.region.x);
    }
