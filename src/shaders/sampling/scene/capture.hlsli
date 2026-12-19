void capture(uint2 p){
    uint4 cfg=TI_RAW(9u);
    uint width=min(4096u,cfg.z-cfg.w);
    if(p.x>=width)return;
    uint i=cfg.w+p.x+p.y*width;
    if(i>=cfg.z)return;
    p=uint2(i&4095u,i>>12u);
    if(i<cfg.x){
        dst[p]=asfloat(objects.Load4(32+80*(i/3)+16*(i%3)));
    }else{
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
