RWByteAddressBuffer next_queue : register(u0);
RWByteAddressBuffer launch : register(u1);
[numthreads(8,8,1)]
void reset_paths(uint lane:SV_GroupIndex){
    if(lane!=0)return;
    next_queue.Store4(0,uint4(0,0,0,0));
    // An empty queue launches one guarded group on both native backends.
    launch.Store3(0,uint3(1,1,1));
    launch.Store3(12,uint3(1,1,1));
}
