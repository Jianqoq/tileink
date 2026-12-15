Texture2D<float4> direct_light:register(t0);
Texture2D<float4> base_color:register(t1);
Texture2D<float4> diffuse:register(t2);
Texture2D<float4> specular:register(t3);
#ifdef __spirv__
[[vk::image_format("rgba16f")]]
#endif
RWTexture2D<float4> result:register(u4);

float3 radiance(float3 c){
    float t=c.x-c.z;
    return max(float3(t+c.y,c.x+c.z,t-c.y),0.0f);
}
[numthreads(8,8,1)]
void compose_paths(uint2 p:SV_DispatchThreadID){
    uint w,h;
    direct_light.GetDimensions(w,h);
    if(p.x>=w||p.y>=h)return;
    float4 base=direct_light[p];
    float4 tint=base_color[p];
    if(tint.a>0.0f){
        base.rgb+=tint.rgb*radiance(diffuse[p].rgb)+radiance(specular[p].rgb);
    }
    // Fog consumes primary distance in alpha after reconstruction.
    result[p]=base;
}
