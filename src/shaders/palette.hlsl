ByteAddressBuffer bones : register(t0);
RWByteAddressBuffer palette : register(u1);
#define BONE(i) asfloat(bones.Load4(16u*(i)))
#define JOINT(i,v) palette.Store4(16u*(i),asuint(v))
[numthreads(64,1,1)]
void compose_joints(uint i:SV_DispatchThreadID){
/* COMPOSE */
}
