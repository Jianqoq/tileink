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
#if RR
#ifdef __spirv__
#define SCALAR_IMAGE [[vk::image_format("r32f")]] RWTexture2D<float>
#define VELOCITY_IMAGE [[vk::image_format("rg16f")]] RWTexture2D<float2>
#else
#define SCALAR_IMAGE RWTexture2D<float>
#define VELOCITY_IMAGE RWTexture2D<float2>
#endif
VELOCITY_IMAGE motion_out:register(u4);
#if !SHARED_SURFACE
HALF_IMAGE normal_out:register(u5);
#endif
SCALAR_IMAGE depth_out:register(u6);
SCALAR_IMAGE spec_out:register(u9);
HALF_IMAGE hdr_out:register(u10);
SCALAR_IMAGE distance_out:register(u11);
VELOCITY_IMAGE reflection_out:register(u12);
Texture2D<float4> optics:register(t13);
#else
HALF_IMAGE motion_out:register(u4);
#ifdef __spirv__
[[vk::image_format("rgb10a2")]]
#endif
RWTexture2D<float4> normal_out:register(u5);
HALF_IMAGE depth_out:register(u6);
HALF_IMAGE spec_out:register(u9);
#endif
#if !SHARED_SURFACE
HALF_IMAGE albedo_out:register(u7);
HALF_IMAGE diffuse_out:register(u8);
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
#if !RR
// A surface seen only along one axis (a sliver, bevel or wire) has no
// two-dimensional footprint for spatial reconstruction. Do not let a
// neighboring wall supply its radiance. Use geometric, not mapped, normals.
bool supports_guide(int2 q,int2 extent,float id,float3 n){
    if(any(q<0)||any(q>=extent))return false;
    return visibility[q+int2(0,extent.y)].x==id && dot(visibility[q].xyz,n)>0.9999f;
}
bool has_footprint(int2 p,int2 extent){
    float id=visibility[p+int2(0,extent.y)].x;
    float3 n=visibility[p].xyz;
    return (supports_guide(p+int2(1,0),extent,id,n)||supports_guide(p-int2(1,0),extent,id,n)) &&
           (supports_guide(p+int2(0,1),extent,id,n)||supports_guide(p-int2(0,1),extent,id,n));
}
#endif
[numthreads(8,8,1)]
void prepare(uint2 p:SV_DispatchThreadID){
    uint w,h;combined.GetDimensions(w,h);
    if(p.x>=w||p.y>=h)return;
    uint2 step_y=uint2(0,h);
    float4 position=visibility[p+3*step_y];
    float z=position.w>0?min(65504,abs(dot(vz,position))):65504;
    float4 d=lobes[p],s,specular;
#if SHARED_SURFACE
    s=float4(0,0,0,d.y);
    d.w=d.x;
    // The producer stores the same dominant hit distance beside the IDs.
    float4 target=optics[p+step_y];
    specular=float4(0,0,0,target.x<0?0:target.w);
#else
    float4 nr;
    float3 base;
#if RR
    // Negative selects distance-only guides. Zero is full split RGB,
    // positive additionally supplies multisample coverage.
    if(shift.z<0){
        s=float4(0,0,0,d.y);
        d.w=d.x;
        nr=lobes[p+step_y];
        base=lobes[p+2*step_y].rgb;
        specular=lobes[p+3*step_y];
    }else
#endif
    {
        s=lobes[p+step_y];nr=lobes[p+2*step_y];
        specular=lobes[p+4*step_y];
        base=lobes[p+3*step_y].rgb;
    }
#endif
    if(specular.w>0)s.w=specular.w;
#if !SHARED_SURFACE
    float3 n=dot(nr.xyz,nr.xyz)>0?normalize(nr.xyz):float3(0,0,1);
    float4 layer=float4(0,0,0,1);
    if(shift.z>0)layer=lobes[p+6*step_y];
#endif
#if !RR
    layer.w=abs(layer.w);
    // A sky guide has no finite depth for a foreground fragment.
    // Preserve the measured pixel in composition in that case.
    float coverage=position.w>0?layer.w:0;
    // Encode only the composition choice in FP16. Read the actual
    // coverage from the full-precision atlas, including near-unity values.
    float resolve=1;
    if(shift.z>0 && layer.w<1)
        resolve=coverage>0 && has_footprint(p,uint2(w,h))?0.5f:0;
#endif
    float2 mv=visibility[p+2*step_y].xy;
#if RR
    // A rejected reflection must never invalidate the primary surface.
    // optics.xy is the mirror path even when transmission dominates.
    motion_out[p]=clamp((mv+shift.xy)/float2(w,h),-2,2);
    // An untraced lobe has no reflected object. Only a traced optical
    // path can carry a rejection, even when its hit distance is finite.
    float2 reflected=0;
    if(shift.w>0 && specular.w>0)
        reflected=clamp((optics[p].xy+shift.xy)/float2(w,h),-2,2);
    reflection_out[p]=reflected;
    depth_out[p]=z;
#else
    // NRD has one motion guide.
    if(specular.w>0 && specular.w<65504)
        mv=float2(lobes[p+3*step_y].w,lobes[p+5*step_y].w);
    motion_out[p]=float4(clamp((mv+shift.xy)/float2(w,h),-2,2),0,0);
    depth_out[p]=float4(z,0,0,0);
#endif
#if RR
#if !SHARED_SURFACE
    normal_out[p]=float4(n,nr.w);
    // Directly visible sky and emission carry no scattered-light noise.
    // Do not erase subpixel emitters by reconstructing them from a single
    // depth. Never bypass RR on a pixel containing reflected radiance.
    bool visible_only=layer.w<0 && layer.w>-1 && any(combined[p].rgb>0);
    albedo_out[p]=float4(base,visible_only?1:0);
    diffuse_out[p]=float4(specular.xyz,0);
#endif
    spec_out[p]=s.w;
    float4 hdr=combined[p];
#if SHARED_SURFACE
    // A negative receiver ID carries exact primary sunlight on a diffuse
    // sheet. The SDK reconstructs all stochastic radiance, including sky,
    // reflections and indirect light. Never interpret blue as hit distance.
    if(target.x<0)hdr.rgb-=target.yzw;
#endif
    hdr_out[p]=clamp(hdr,0,65504);
    distance_out[p]=d.w;
#else
    float3 q=n/dot(abs(n),1.0f.xxx);
    float r=max(nr.w,1.5f/512)*(n.z<0?-1:1);
    normal_out[p]=float4(float3(q.x+q.y,q.y-q.x,r)*0.5f+0.5f,0);
    float3 tint=max(0.02f,base);
    albedo_out[p]=float4(tint,z<65000 && combined[p].w==1?resolve:0);
    diffuse_out[p]=pack_signal(float4(d.rgb/tint,d.w),z,1);
    spec_out[p]=pack_signal(s,z,nr.w);
#endif
}
