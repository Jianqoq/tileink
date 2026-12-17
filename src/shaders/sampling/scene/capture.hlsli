void capture(uint2 p){
    uint w,h; dst.GetDimensions(w,h);
    uint4 cfg=TI_RAW(0);
    uint width=min(w,cfg.z-cfg.w);
    if(p.x>=width)return;
    uint i=cfg.w+p.x+p.y*width;
    if(i>=cfg.z)return;
    p=uint2(i%w,i/w);
    if(i<cfg.x){
        dst[p]=asfloat(objects.Load4(32+80*(i/3)+16*(i%3)));
    }else if(i<cfg.x+cfg.y){
        uint v=TI_RAW(1+i-cfg.x).x;
        dst[p]=float4(v&65535u,v>>16,0,0);
    }else{
        uint lo=0,hi=cfg.y;
        while(lo<hi){
            uint mid=(lo+hi)>>1;
            if(TI_RAW(1+mid).y<=i)lo=mid+1;else hi=mid;
        }
        uint addr=48*(i-TI_RAW(1+lo).x);
        dst[p]=float4(asfloat(mesh_buffers[NonUniformResourceIndex(3*lo+2)].Load3(addr)),1);
    }
}
