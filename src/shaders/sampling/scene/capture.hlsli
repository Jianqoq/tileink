void capture(uint2 p){
    uint w,h; dst.GetDimensions(w,h);
    if(p.x>=w||p.y>=h)return;
    uint i=p.x+p.y*w;
    uint3 cfg=TI_RAW(0).xyz;
    if(i>=cfg.z)return;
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
