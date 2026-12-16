uint4 info=worklist.Load4(0);
    if(info.w!=0){
        uint block=p.x/8u+(p.y/8u)*4096u;
        if(block>=info.z)return;
        uint near_blocks=(info.x+63u)/64u;
        bool far_class=block>=near_blocks;
        uint job=(far_class?block-near_blocks:block)*64u+lane;
        if(job>=(far_class?info.y:info.x))return;
        if(far_class)job=settings.region.x*settings.region.y-1-job;
        uint index=worklist.Load(16+job*4);
        p=uint2(index%settings.region.x,index/settings.region.x);
    }
