#include <metal_stdlib>
using namespace metal;
#ifdef gather_pose_PASS
kernel void gather_pose(texture2d<float, access::read> positions [[texture(0)]],
    device const uint *topology [[buffer(1)]],device uint *packed_pose [[buffer(2)]],
    uint3 tid [[thread_position_in_grid]]){
    uint i=tid.x+2097152*tid.y,n=topology[0];
    if(i>=n)return;
    uint v=topology[i+2];
    float3 p=positions.read(uint2((v%256)*3,v/256)).xyz;
    for(uint k=0;k<3;++k)packed_pose[3*i+k]=as_type<uint>(p[k]);
    if(i<topology[1])for(uint k=0;k<2;++k)packed_pose[3*n+2*i+k]=topology[2+n+2*i+k];
}
#else
#ifdef refit_pose_PASS
#define POSE_FN refit_pose
#else
#define POSE_FN write_pose
#endif
kernel void POSE_FN(device const packed_float3 *packed_pose [[buffer(0)]],
    device const uint *parameters [[buffer(1)]],device float4 *faces [[buffer(2)]],
#ifdef refit_pose_PASS
    device float4 *nodes [[buffer(3)]],
#endif
    uint3 tid [[thread_position_in_grid]]){
    uint i=tid.x+2097152*tid.y,n=parameters[0];
    if(i>=n)return;
    float3 a=packed_pose[3*i];
    uint at=3*(parameters[1]+i);
    faces[at]=float4(a,0);
    faces[at+1]=float4(float3(packed_pose[3*i+1])-a,0);
    faces[at+2]=float4(float3(packed_pose[3*i+2])-a,0);
#ifdef refit_pose_PASS
    if(i>=parameters[2])return;
    device const uint *span=reinterpret_cast<device const uint *>(packed_pose+3*n)+2*i;
    float3 lo=packed_pose[3*span[0]],hi=lo;
    for(uint j=3*span[0]+1;j<3*span[1];++j){
        float3 p=packed_pose[j];lo=min(lo,p);hi=max(hi,p);
    }
    nodes[2*(parameters[3]+i)].xyz=lo;
    nodes[2*(parameters[3]+i)+1].xyz=hi;
#endif
}
#endif
