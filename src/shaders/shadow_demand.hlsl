// One receiver per 4x4 block. Late results may affect refinement only.
ByteAddressBuffer config:register(t0);
Texture2D<float4> depth_map:register(t1);
RWByteAddressBuffer counts:register(u2);
float4x4 matrix_at(uint addr){
    return transpose(float4x4(asfloat(config.Load4(addr)),asfloat(config.Load4(addr+16)),
        asfloat(config.Load4(addr+32)),asfloat(config.Load4(addr+48))));
}
[numthreads(8,8,1)]
void receivers(uint3 tid:SV_DispatchThreadID){
    float4 spec=asfloat(config.Load4(64));
    uint2 xy=tid.xy*4+1;
    if(any(xy>=uint2(spec.xy)))return;
    float4 d=depth_map.Load(int3(xy,0));
    if(d.a==0)return;
    float z=dot(round(d.rgb*255.0f),float3(1,256,65536))/16777215.0f;
    float2 p=((float2(xy)+0.5f)/spec.xy)*float2(2,-2)+float2(-1,1);
    float4 world=mul(matrix_at(0),float4(p,z,1));
    if(world.w<=0)return;
    world/=world.w;
    float distance_to_view=dot(asfloat(config.Load4(96)),world);
    uint split=0;
    if(spec.z>1)split=uint(dot(float4(distance_to_view>asfloat(config.Load4(80))),float4(1,1,1,1)));
    if(split>=uint(spec.z))return;
    float3 q=mul(matrix_at(112+64*split),world).xyz;
    if(any(abs(q.xy)>1)||q.z<=0||q.z>=1)return;
    uint2 cell=min(uint2(q.xy*float2(2,-2)+2),uint2(3,3));
    counts.InterlockedAdd(4*(16*split+4*cell.y+cell.x),1);
}