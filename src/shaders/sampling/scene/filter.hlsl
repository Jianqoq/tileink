// Only the SDK boundary converts linear transport to FP16 and packed normals.
// Pixel-space velocities include the two projection offsets; SDK motion does not.
cbuffer Params : register(b0){float4 vz;float4 shift;};
Texture2D<float4> visibility:register(t1);
Texture2D<float4> lobes:register(t2);
Texture2D<float4> combined:register(t3);
#ifdef __spirv__
#define HALF_IMAGE [[vk::image_format("rgba16f")]] RWTexture2D<float4>
#else
#define HALF_IMAGE RWTexture2D<float4>
#endif
HALF_IMAGE motion_out:register(u4);
#if RR
HALF_IMAGE normal_out:register(u5);
#else
#ifdef __spirv__
[[vk::image_format("rgb10a2")]]
#endif
RWTexture2D<float4> normal_out:register(u5);
#endif
HALF_IMAGE depth_out:register(u6);
HALF_IMAGE albedo_out:register(u7);
HALF_IMAGE diffuse_out:register(u8);
HALF_IMAGE spec_out:register(u9);
#if RR
HALF_IMAGE hdr_out:register(u10);
HALF_IMAGE distance_out:register(u11);
#endif
float4 pack_signal(float4 value,float z,float rough){
    float3 c=clamp(value.rgb,0,65504);
#if RELAX
    return float4(c,clamp(value.w,0,65504));
#else
    float y=dot(c,float3(0.25f,0.5f,0.25f));
    float weight=(1-exp2(-200*rough*rough))*sqrt(rough);
    float range=(3+0.1f*z)*(20-19*weight);
    float hit=value.w<=0?1:clamp(value.w/range,0.0001f,1);
    return float4(y,0.5f*(c.r-c.b),c.g-y,hit);
#endif
}
[numthreads(8,8,1)]
void prepare(uint2 p:SV_DispatchThreadID){
    uint w,h;combined.GetDimensions(w,h);
    if(p.x>=w||p.y>=h)return;
    uint2 step_y=uint2(0,h);
    float4 position=visibility[p+3*step_y];
    float z=position.w>0?min(65504,abs(dot(vz,position))):65504;
    float4 d=lobes[p],s=lobes[p+step_y],nr=lobes[p+2*step_y];
    float4 specular=lobes[p+4*step_y];
    if(specular.w>0)s.w=specular.w;
    float3 base=lobes[p+3*step_y].rgb;
    float2 mv=visibility[p+2*step_y].xy;
    // Both native SDKs take one velocity. Smooth surfaces carry the
    // dominant secondary path, other pixels retain primary geometry motion.
    if(specular.w>0 && specular.w<65504)
        mv=float2(lobes[p+3*step_y].w,lobes[p+5*step_y].w);
    motion_out[p]=float4(clamp((mv+shift.xy)/float2(w,h),-2,2),0,0);
    depth_out[p]=float4(z,0,0,0);
    float3 n=dot(nr.xyz,nr.xyz)>0?normalize(nr.xyz):float3(0,0,1);
#if RR
    normal_out[p]=float4(n,nr.w);
    albedo_out[p]=float4(base,0);
    diffuse_out[p]=float4(specular.xyz,0);
    spec_out[p]=float4(s.w,0,0,0);
    hdr_out[p]=clamp(combined[p],0,65504);
    distance_out[p]=float4(d.w,0,0,0);
#else
    float3 q=n/dot(abs(n),1.0f.xxx);
    float r=max(nr.w,1.5f/512)*(n.z<0?-1:1);
    normal_out[p]=float4(float3(q.x+q.y,q.y-q.x,r)*0.5f+0.5f,0);
    float3 tint=max(0.02f,base);
    albedo_out[p]=float4(tint,z<65000 && combined[p].w==1);
    diffuse_out[p]=pack_signal(float4(d.rgb/tint,d.w),z,1);
    spec_out[p]=pack_signal(s,z,nr.w);
#endif
}
