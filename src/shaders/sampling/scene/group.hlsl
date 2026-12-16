// 32^3 spatial cells, scanned in blocks of 64. Block totals follow the bins.
ByteAddressBuffer config : register(t0);
ByteAddressBuffer objects : register(t1);
RWByteAddressBuffer work : register(u2);
RWByteAddressBuffer assignment : register(u3);
groupshared uint prefix[64];

uint ordered(float x) {
    uint u=asuint(x);
    return u ^ ((u>>31) ? 0xffffffffu : 0x80000000u);
}
float decode(uint u) { return asfloat(u ^ ((u>>31) ? 0x80000000u : 0xffffffffu)); }
uint spread(uint v) {
    v=(v|(v<<8))&0x100f;
    v=(v|(v<<4))&0x10c3;
    return (v|(v<<2))&0x1249;
}
uint block_scan(uint lane,uint x) {
    prefix[lane]=x;
    GroupMemoryBarrierWithGroupSync();
    [unroll] for(uint d=1;d<64;d*=2){
        uint v=lane>=d?prefix[lane-d]:0;
        GroupMemoryBarrierWithGroupSync();
        prefix[lane]+=v;
        GroupMemoryBarrierWithGroupSync();
    }
    return prefix[lane]-x;
}
[numthreads(8,8,1)]
void group_instances(uint3 group:SV_GroupID,uint lane:SV_GroupIndex) {
    uint block=group.x+65535*group.y,i=64*block+lane;
    uint4 c=config.Load4(0);
    if(c.x==0) {
        work.Store(32+i*4,0);
        if(i<6)work.Store(4*i,i<3?0xffffffffu:0);
    } else if(c.x==3) {
        uint v=work.Load(32+i*4);
        uint start=block_scan(lane,v);
        work.Store(32+i*4,start);
        if(lane==63)work.Store(131104+block*4,start+v);
    } else if(c.x==4) {
        uint sum=0,first=131104+lane*32;
        [unroll] for(uint j=0;j<8;j++)sum+=work.Load(first+4*j);
        sum=block_scan(lane,sum);
        [unroll] for(uint k=0;k<8;k++){
            uint n=work.Load(first+4*k);
            work.Store(first+4*k,sum);
            sum+=n;
        }
    } else if(i<c.w) {
        if(c.x==1){
            [unroll] for(uint axis=0;axis<3;axis++){
                uint key=ordered(asfloat(objects.Load(44+80*i+16*axis)));
                work.InterlockedMin(4*axis,key);
                work.InterlockedMax(12+4*axis,key);
            }
        } else if(c.x==2){
            uint cell=0;
            [unroll] for(uint axis=0;axis<3;axis++){
                float lo=decode(work.Load(4*axis)),hi=decode(work.Load(12+4*axis));
                float t=asfloat(objects.Load(44+80*i+16*axis));
                float q=saturate((0.5*t-0.5*lo)/max(0.5*hi-0.5*lo,1e-20));
                cell|=spread(min(31u,uint(q*32)))<<axis;
            }
            work.InterlockedAdd(32+4*cell,1);
            assignment.Store(4*i,cell);
        } else {
            uint cell=assignment.Load(4*i),rank;
            work.InterlockedAdd(32+4*cell,1,rank);
            assignment.Store(4*i,(rank+work.Load(131104+(cell>>6)*4))/c.z);
        }
    } else if(c.x==5 && i<c.y) assignment.Store(4*i,i/c.z);
}
