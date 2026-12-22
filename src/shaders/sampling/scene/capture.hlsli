void capture(uint2 p){
    uint4 cfg=TI_RAW(9u);
    // cfg.z counts work items. Sparse updates select one or two dirty masks.
    // cfg.x is the physical affine prefix in the retained texture.
    uint count=cfg.z;
    uint width=min(4096u,count);
    if(p.x>=width)return;
    uint i=p.x+p.y*width;
    if(i>=count)return;
#if TI_CAPTURE_DIRTY
    // One lane per slot. Retained images need both consecutive updates,
    // including slots which stopped moving in the latest update.
    uint2 bits=worklist.Load2(8u*(i>>5u));
    uint active=bits.x|(cfg.w!=0?bits.y:0u);
    if((active&(1u<<(i&31u)))==0u)return;
    [unroll] for(uint r=0u;r<3u;r++){
        uint address=3u*i+r;
        dst[uint2(address&4095u,address>>12u)]=asfloat(objects.Load4(32u+80u*i+16u*r));
    }
#else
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
        i-=cfg.w;
        uint lo=0,hi=cfg.y;
        while(lo<hi){
            uint mid=(lo+hi)>>1;
            if(TI_RAW(10u+mid).y<=i)lo=mid+1;else hi=mid;
        }
        uint4 range=TI_RAW(10u+lo);
        uint local=i-(range.z>>1u);
        uint dstIndex=range.x+local;
        p=uint2(dstIndex&4095u,dstIndex>>12u);
        uint addr=(32u+16u*(range.z&1u))*local;
        dst[p]=float4(asfloat(mesh_buffers[NonUniformResourceIndex(3*lo+2)].Load3(addr)),1);
    }
#endif
}
