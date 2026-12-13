// One workgroup reduces a 16 x 16 tile to sixteen 4 x 4 maxima and
// their 16 x 16 parent. Uncovered and padded pixels stay at far depth.
Texture2D<float4> z_map : register(t0);
RWByteAddressBuffer pyramid : register(u1);
groupshared float depths[64];
[numthreads(8,8,1)]
void reduce_depth(uint3 group:SV_GroupID, uint lane:SV_GroupIndex){
    uint w,h;
    z_map.GetDimensions(w,h);
    uint block=lane/4;
    uint2 origin=group.xy*16+uint2(block%4,block/4)*4+uint2(lane&1,(lane>>1)&1)*2;
    float farthest=0;
    [unroll]for(uint j=0;j<4;++j){
        uint2 p=origin+uint2(j&1,j>>1);
        float4 z=z_map.Load(int3(min(p,uint2(w-1,h-1)),0));
        float d=dot(z.rgb,float3(255,65280,16711680))/16777215.0f;
        farthest=max(farthest,(p.x>=w||p.y>=h||z.a==0)?1.0f:d);
    }
    depths[lane]=farthest;
    GroupMemoryBarrierWithGroupSync();
    uint offset=17*(group.y*((w+15)/16)+group.x);
    if((lane&3)==0){
        float d=max(max(farthest,depths[lane+1]),max(depths[lane+2],depths[lane+3]));
        depths[lane]=d;
        pyramid.Store(4*(offset+block),asuint(d));
    }
    GroupMemoryBarrierWithGroupSync();
    if(lane==0){
        float d=0;
        [unroll]for(uint i=0;i<64;i+=4)d=max(d,depths[i]);
        pyramid.Store(4*(offset+16),asuint(d));
    }
}
