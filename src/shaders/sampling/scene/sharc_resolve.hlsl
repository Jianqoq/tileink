// Per slot: identity, RGB sums, observation count, overflow,
// resolved radiance RGB, packed age and effective sample count.
RWByteAddressBuffer grid:register(u0);
[numthreads(8,8,1)]
void sharc_resolve(uint2 p:SV_DispatchThreadID){
    uint index=p.x+p.y*TI_SHARC_WIDTH;
    if(p.x>=TI_SHARC_WIDTH || index>=TI_SHARC_SLOTS)return;
    uint a=TI_SHARC_BASE+index*TI_SHARC_BYTES;
    if(grid.Load(a)==0u)return;
    uint4 sum=grid.Load4(a+4u);
    uint flags=grid.Load(a+20u);
    uint4 old=grid.Load4(a+24u);
    uint count=old.w&65535u;
    uint age=old.w>>16u;
    if(flags!=0u || (sum.w==0u && (age>=15u || count==0u))){
        // Evict both the tag and history so a new owner inherits nothing.
        grid.Store4(a,0u);
        grid.Store4(a+16u,0u);
        grid.Store2(a+32u,0u);
    }else if(sum.w==0u){
        grid.Store(a+36u,old.w+65536u);
    }else{
        // Bound the influence of old observations without clipping HDR.
        uint weight=count>>min(age/4u,4u);
        float3 rgb=asfloat(old.xyz)*float(weight)+float3(sum.xyz)*(1.0f/65536.0f);
        uint total=weight+sum.w;
        grid.Store4(a+24u,uint4(asuint(rgb/float(total)),min(total,32u)));
        grid.Store4(a+4u,0u);
    }
}
