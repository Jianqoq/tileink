#ifdef gather_pose_PASS
Texture2D<float4> positions:register(t0);
ByteAddressBuffer topology:register(t1);
RWByteAddressBuffer packed_pose:register(u2);
[numthreads(64,1,1)]
void gather_pose(uint3 tid:SV_DispatchThreadID){
    uint i=tid.x+2097152*tid.y;
    uint2 sizes=topology.Load2(0);
    if(i>=sizes.x)return;
    uint v=topology.Load(8+4*i);
    packed_pose.Store3(12*i,asuint(positions.Load(int3((v%256)*3,v/256,0)).xyz));
    if(i<sizes.y)packed_pose.Store2(12*sizes.x+8*i,topology.Load2(8+4*sizes.x+8*i));
}
#else
ByteAddressBuffer packed_pose:register(t0);
ByteAddressBuffer parameters:register(t1);
RWByteAddressBuffer faces:register(u2);
#ifdef refit_pose_PASS
RWByteAddressBuffer nodes:register(u3);
[numthreads(64,1,1)]
void refit_pose(uint3 tid:SV_DispatchThreadID)
#else
[numthreads(64,1,1)]
void write_pose(uint3 tid:SV_DispatchThreadID)
#endif
{
    uint i=tid.x+2097152*tid.y;
    uint4 cfg=parameters.Load4(0);
    if(i>=cfg.x)return;
    float3 a=asfloat(packed_pose.Load3(36*i));
    uint at=48*(cfg.y+i);
    faces.Store4(at,asuint(float4(a,0)));
    faces.Store4(at+16,asuint(float4(asfloat(packed_pose.Load3(36*i+12))-a,0)));
    faces.Store4(at+32,asuint(float4(asfloat(packed_pose.Load3(36*i+24))-a,0)));
#ifdef refit_pose_PASS
    // Each subtree covers a contiguous run. Reading the immutable pose
    // avoids inter-workgroup dependencies; skip and leaf metadata stay intact.
    if(i>=cfg.z)return;
    uint2 span=packed_pose.Load2(36*cfg.x+8*i)*3;
    float3 lo=asfloat(packed_pose.Load3(12*span.x)),hi=lo;
    for(uint j=span.x+1;j<span.y;++j){
        float3 p=asfloat(packed_pose.Load3(12*j));
        lo=min(lo,p); hi=max(hi,p);
    }
    nodes.Store3(32*(cfg.w+i),asuint(lo));
    nodes.Store3(32*(cfg.w+i)+16,asuint(hi));
#endif
}
#endif
