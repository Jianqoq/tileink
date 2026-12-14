// One row per workgroup. Reverse once, then perform eight radix-2 stages.
// The barriers separate all reads and writes, including across GPU waves.
scratch[REVERSE_BITS(lane)>>24u]=value;
SYNC_GROUP;
for(uint stride=1u;stride<256u;stride*=2u){
    uint j=lane&(stride-1u);
    uint base=lane&~stride;
    float4 a=scratch[base],b=scratch[base+stride];
    float phase=3.14159265359f*float(j)/float(stride);
    float2 twiddle=float2(cos(phase),sin(phase));
    float4 v=float4(cmul(twiddle,b.xy),cmul(twiddle,b.zw));
    SYNC_GROUP;
    scratch[lane]=(lane&stride)==0u?a+v:a-v;
    SYNC_GROUP;
}
STORE(uint2(p.y&255u,(p.y&~255u)+lane),scratch[lane]);
