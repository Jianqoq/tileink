ByteAddressBuffer counters : register(t0);
RWByteAddressBuffer queue : register(u1);
RWByteAddressBuffer arguments : register(u2);

[numthreads(8,8,1)]
void finish_queue(uint lane:SV_GroupIndex) {
    if(lane!=0) return;
    uint2 counts=counters.Load2(0);
    // When compaction can save less than one lane in eight, preserve
    // screen coherence and skip all index reads during traversal.
    uint2 size=counters.Load2(8);
    uint n=size.x*size.y;
    if(counts.x+counts.y>=n-n/8) {
        queue.Store4(0,uint4(0,0,0,0));
        arguments.Store3(0,uint3((size+7)/8,1));
        return;
    }
    uint2 blocks=(counts+63)/64;
    uint groups=blocks.x+blocks.y;
    // Pack tall launches into two dimensions, including the zero-work case.
    uint y=max(1u,(groups+65534u)/65535u), x=(groups+y-1u)/y;
    queue.Store4(0,uint4(counts,blocks.x,x));
    arguments.Store3(0,uint3(x,y,1));
}
