// Two lists grow inward from opposite ends. Each ray belongs to at most
// one class, so the lists always fit into a single pixel-sized allocation.
ByteAddressBuffer config : register(t0);
Texture2D<float4> rays : register(t1);
RWByteAddressBuffer counters : register(u2);
RWByteAddressBuffer queue : register(u3);
#ifdef __spirv__
[[vk::image_format("rgba32f")]]
#endif
RWTexture2D<float4> result : register(u4);
groupshared uint widths[2],bases[2];
[numthreads(8,8,1)]
void enqueue(uint2 p:SV_DispatchThreadID,uint lane:SV_GroupIndex){
    uint2 size=config.Load2(0);
    if(lane<2)widths[lane]=0;
    GroupMemoryBarrierWithGroupSync();
    bool valid=false;
    uint cls=0,slot=0;
    if(all(p<size)){
        uint2 dy=uint2(0,size.y);
        float4 a=rays.Load(int3(p,0)),b=rays.Load(int3(p+dy,0));
        valid=all(isfinite(a))&&all(isfinite(b))&&dot(b.xyz,b.xyz)>0&&a.w>=0&&b.w>a.w;
        if(valid){
            cls=uint(b.w>asfloat(config.Load(8)));
            InterlockedAdd(widths[cls],1,slot);
        }else{
            result[p]=float4(0,0,0,-1);
            result[p+dy]=0; result[p+2*dy]=0;
        }
    }
    GroupMemoryBarrierWithGroupSync();
    if(lane<2){
        if(widths[lane]>0) counters.InterlockedAdd(lane*4,widths[lane],bases[lane]);
    }
    GroupMemoryBarrierWithGroupSync();
    if(valid){
        uint i=bases[cls]+slot;
        if(cls!=0)i=size.x*size.y-1-i;
        queue.Store(16+i*4,p.x+p.y*size.x);
    }
}
