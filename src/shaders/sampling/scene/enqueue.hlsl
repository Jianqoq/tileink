// Two lists grow inward from opposite ends. Each ray belongs to at most
// one class, so the lists always fit into a single pixel-sized allocation.
ByteAddressBuffer config : register(t0);
Texture2D<float4> rays : register(t1);
RWByteAddressBuffer arguments : register(u2);
RWByteAddressBuffer queue : register(u3);
#ifdef __spirv__
[[vk::image_format("rgba32f")]]
#endif
RWTexture2D<float4> result : register(u4);
// Lanes stay in their 8x8 screen tile. Reserve each occupied length class
// once per wave. Dense opposing directions grow from opposite ends of that
// reservation, sparse/coherent rays keep their native screen order.
void append_ray(uint cls,uint index,uint total,float3 direction){
    uint count=WaveActiveCountBits(true);
    uint first=0;
    if(WaveIsFirstLane()){
        queue.InterlockedAdd(4*cls,count,first);
        // At most one new 64-ray block per reservation. Only its owner
        // grows the indirect launch. No finalization dispatch or CPU poll.
        if((first+count+63u)/64u>(first+63u)/64u){
            uint block;
            queue.InterlockedAdd(8,1,block);
            arguments.InterlockedMax(0,min(block+1u,4096u));
            if(block>=4096u)arguments.InterlockedMax(4,1u+block/4096u);
        }
    }
    first=WaveReadLaneFirst(first);
    bool reverse=count>=8 && dot(direction,WaveReadLaneFirst(direction))<0;
    uint back=WavePrefixCountBits(reverse);
    uint forward=WavePrefixCountBits(true)-back;
    uint slot=reverse?count-1-back:forward;
    uint i=first+slot;
    queue.Store(16+4*(cls==0?i:total-1-i),index);
}
[numthreads(8,8,1)]
void enqueue(uint2 p:SV_DispatchThreadID){
    uint2 size=config.Load2(0);
    if(any(p>=size))return;
    uint2 dy=uint2(0,size.y);
    float4 a=rays.Load(int3(p,0)),b=rays.Load(int3(p+dy,0));
    if(!all(isfinite(a))||!all(isfinite(b))||dot(b.xyz,b.xyz)<=0||a.w<0||b.w<=a.w){
        result[p]=float4(0,0,0,-1);
        result[p+dy]=0;result[p+2*dy]=0;
        return;
    }
    uint index=p.x+p.y*size.x;
    [branch] if(b.w>asfloat(config.Load(8)))append_ray(1,index,size.x*size.y,b.xyz);
    else append_ray(0,index,size.x*size.y,b.xyz);
}
