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
    float4 ocean=asfloat(config.Load4(112));
    if(d.a==0&&ocean.w==0)return;
    float z=dot(round(d.rgb*255.0f),float3(1,256,65536))/16777215.0f;
    float2 p=((float2(xy)+0.5f)/spec.xy)*float2(2,-2)+float2(-1,1);
    // The ocean is composed after the depth pass. Intersect the mean
    // water plane in homogeneous clip space to include even sky pixels,
    // but never request a water page behind visible opaque geometry.
    float4x4 inv=matrix_at(0);
    if(d.a==0)z=1.0f;
    bool water=false;
    if(ocean.w>0.0f){
        float4 a=mul(inv,float4(p,0,1)),b=mul(inv,float4(0,0,1,0));
        float den=b.y-ocean.x*b.w;
        if(abs(den)>1e-9f){
            float t=(ocean.x*a.w-a.y)/den;
            water=t>0.0f&&t<z;
            if(water)z=t;
        }
    }
    if(!water&&d.a==0)return;
    float4 world=mul(inv,float4(p,z,1));
    if(world.w<=0)return;
    world/=world.w;
    float distance_to_view=dot(asfloat(config.Load4(96)),world);
    uint split=0;
    bool nested=water||spec.w<0.0f;
    if(!nested&&spec.z>1)split=uint(dot(float4(distance_to_view>asfloat(config.Load4(80))),float4(1,1,1,1)));
    if(split>=uint(spec.z))return;
    float3 q=mul(matrix_at(128+64*split),world).xyz;
    // Match nested_visibility's preference for the finest covering map.
    while(nested&&split+1<uint(spec.z)&&(any(abs(q.xy)>=1.0f-ocean.y)||q.z<=0||q.z>=1)){
        ++split;
        q=mul(matrix_at(128+64*split),world).xyz;
    }
    if(any(abs(q.xy)>1)||q.z<=0||q.z>=1)return;
    uint side=uint(ocean.z);
    uint2 cell=min(uint2((q.xy*float2(0.5f,-0.5f)+0.5f)*ocean.z),side-1u);
    // Weight visible area by unresolved screen-space error, bounded
    // so that a few very near receivers cannot starve the entire scene.
    float inv_radius=length(matrix_at(128+64*split)[0].xyz);
    float pixel_span=abs(spec.w)/max(1e-6f,abs(distance_to_view)*inv_radius);
    uint cost=uint(clamp(pixel_span+0.5f,1.0f,8.0f));
    counts.InterlockedAdd(4*(side*(side*split+cell.y)+cell.x),cost);
}