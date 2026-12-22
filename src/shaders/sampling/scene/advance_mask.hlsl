// Rotate the two dirty sets before any lane can claim a slot. The previous
// set is needed when a double-buffered motion image is two captures old.
RWByteAddressBuffer changed : register(u0);
[numthreads(8,8,1)]
void advance_mask(uint3 group:SV_GroupID, uint lane:SV_GroupIndex) {
    uint address = (group.x*64u+lane)*8u;
    uint bytes;
    changed.GetDimensions(bytes);
    if(address>=bytes)return;
    uint previous=0;
#ifndef FIRST_MASK
    previous=changed.Load(address);
#endif
    changed.Store2(address,uint2(0u,previous));
}
