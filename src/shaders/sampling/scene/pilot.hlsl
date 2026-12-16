// A wrong estimate may only cost work. Direct traversal checks every
// interval again, and the compact path always scans the complete input.
ByteAddressBuffer config : register(t0);
Texture2D<float4> rays : register(t1);
RWByteAddressBuffer counters : register(u2);
RWByteAddressBuffer launch : register(u3);

groupshared uint live, cones;

[numthreads(8,8,1)]
void classify_queue(uint lane:SV_GroupIndex) {
    if(lane==0){live=0;cones=0;}
    GroupMemoryBarrierWithGroupSync();
    uint2 size=config.Load2(0);
    // Vary the sample phase within the screen strata to avoid aliasing
    // regular checkerboards and every-nth-pixel continuation patterns.
    uint n=size.x*size.y;
    uint stride=max(1u,n/64);
    uint i=(lane*stride+((lane*2654435769u)>>8)%stride)%n;
    uint2 p=uint2(i%size.x,i/size.x);
    float4 a=rays.Load(int3(p,0)), b=rays.Load(int3(p+uint2(0,size.y),0));
    if(all(isfinite(a)) && all(isfinite(b)) && dot(b.xyz,b.xyz)>0 && a.w>=0 && b.w>a.w){
        float3 m=abs(b.xyz);
        uint axis=m.x>m.y?(m.x>m.z?0:2):(m.y>m.z?1:2);
        InterlockedOr(cones,1u<<(axis+(b[axis]<0?3:0)));
        InterlockedAdd(live,1);
    }
    GroupMemoryBarrierWithGroupSync();
    if(lane==0){
        bool sort=(cones&(cones>>3))!=0;
        bool direct=live>=56 && !sort;
        counters.Store4(0,uint4(0,0,size));
        counters.Store(16,direct?0:(sort?2:1));
        launch.Store3(0,uint3(direct?uint2(0,1):(size+7)/8,1));
    }
}
