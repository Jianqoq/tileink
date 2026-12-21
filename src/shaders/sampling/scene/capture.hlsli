void capture(uint2 p){
    uint4 cfg=TI_RAW(9u);
    // cfg.x counts stored affine rows, cfg.w counts input rows to
    // visit. A pose-only update skips all the transforms.
    uint count=cfg.z-cfg.x+cfg.w;
    uint width=min(4096u,count);
    if(p.x>=width)return;
    uint i=p.x+p.y*width;
    if(i>=count)return;
    if(i<cfg.w){
        uint obj=i/3u, row=i%3u;
        uint address=i;
        if(cfg.w>cfg.x){
            // A compound instance is a contiguous run of equal records.
            // Only its first logical part publishes the affine rows.
            float alias=asfloat(objects.Load(24+80*obj));
            if(obj>0u){
                if(alias==asfloat(objects.Load(24+80*(obj-1u))))return;
            }
            address=3u*(uint(-alias)-1u)+row;
        }
        p=uint2(address&4095u,address>>12u);
        dst[p]=asfloat(objects.Load4(32+80*obj+16*row));
    }else{
        i=i-cfg.w+cfg.x;
        p=uint2(i&4095u,i>>12u);
        uint lo=0,hi=cfg.y;
        while(lo<hi){
            uint mid=(lo+hi)>>1;
            if(TI_RAW(10u+mid).y<=i)lo=mid+1;else hi=mid;
        }
        uint4 range=TI_RAW(10u+lo);
        uint addr=range.z*(i-range.x);
        dst[p]=float4(asfloat(mesh_buffers[NonUniformResourceIndex(3*lo+2)].Load3(addr)),1);
    }
}
