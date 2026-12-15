#define IMAGE Texture2D<float4>
#define FETCH(img,p) img.Load(int3(p,0))
#define MIX lerp
#define TRANSFORM(m,v) mul(m,v)
#define MOTION_TABLE ByteAddressBuffer
#define COL(t,i,k) asfloat(t.Load4((i)*80+(k)*16))
#define SLOT_WORD(t,i) t.Load((i)*80+64)
float2 cloud_size(IMAGE img){uint w,h; img.GetDimensions(w,h);return float2(w,h);}
/* COMMON */
ConstantBuffer<Params> params : register(b0);
IMAGE scene_map : register(t1);
IMAGE depth_map : register(t2);
IMAGE normal_map : register(t3);
IMAGE glow_map : register(t5);
IMAGE id_map : register(t7);
MOTION_TABLE transforms : register(t8);
IMAGE pose_delta : register(t9);
IMAGE sky_map : register(t10);
IMAGE shadow_map : register(t11);
IMAGE waves_map : register(t12);
IMAGE mirror_map : register(t13);
IMAGE cloud_map : register(t14);
IMAGE ray_map : register(t15);
#ifdef __spirv__
[[vk::image_format("rgba16f")]]
#endif
RWTexture2D<float4> hdr_out : register(u4);
#ifdef __spirv__
[[vk::image_format("rgba8")]]
#endif
RWTexture2D<float4> final_out : register(u6);
ConstantBuffer<Medium> medium:register(b7);
#ifdef __spirv__
[[vk::image_format("rgba16f")]]
#endif
RWTexture2D<float4> column_out:register(u8);
#define SAVE_FOG(dst,c,v) hdr_out[dst]=c;column_out[dst]=v
[numthreads(8,8,1)]
void integrate_fog(uint2 p:SV_DispatchThreadID){
/* COLUMN */
 // Reconstruct alpha from the same sample position as the input. At a
// silhouette the network sees premultiplied black outside the object. Bound
// straight RGB by covered taps to avoid dark or glowing fringes when its edge
// differs from the coverage edge. Fully opaque neighborhoods bypass the clamp.
void color_bounds(float4 c,inout float3 lo,inout float3 hi){
    if(c.a>0.0f){
        float3 straight=c.rgb/c.a;
        lo=min(lo,straight);
        hi=max(hi,straight);
    }
}
// The lit input owns optical coverage. Interpolate only alpha. Packed
// 24-bit depth cannot be linearly sampled across silhouette discontinuities.
[numthreads(8,8,1)]
void restore_scaled(uint2 p:SV_DispatchThreadID){
    if(any(p>=uint2(params.extent.xy)))return;
    uint2 size;
    depth_map.GetDimensions(size.x,size.y);
    float2 uv=clamp((float2(p)+0.5f)*float2(size)/params.extent.xy+params.extent.zw,0.5f,float2(size)-0.5f);
    float2 f=frac(uv-0.5f);
    int2 q=int2(floor(uv-0.5f));
    int2 a=max(q,0),b=min(q+1,int2(size)-1);
    float4 aa=normal_map[a],ab=normal_map[int2(b.x,a.y)];
    float4 ba=normal_map[int2(a.x,b.y)],bb=normal_map[b];
    float alpha=lerp(lerp(aa.a,ab.a,f.x),lerp(ba.a,bb.a,f.x),f.y);
    float3 rgb=scene_map[p].rgb;
    if(alpha>0.0f && min(min(aa.a,ab.a),min(ba.a,bb.a))<1.0f){
        float3 lo=65504.0f,hi=0.0f;
        color_bounds(aa,lo,hi);color_bounds(ab,lo,hi);
        color_bounds(ba,lo,hi);color_bounds(bb,lo,hi);
        rgb=clamp(rgb,alpha*lo,alpha*hi);
    }
    hdr_out[p]=alpha>0.0f?float4(rgb,alpha):float4(0,0,0,0);
    final_out[p]=depth_map[uint2(uv)];
}
[numthreads(8,8,1)]
void expose_scaled(uint2 p:SV_DispatchThreadID){
    if(any(p>=uint2(params.extent.xy)))return;
    uint2 size;
    pose_delta.GetDimensions(size.x,size.y);
    uint2 q=uint2(clamp((float2(p)+0.5f)*float2(size)/params.extent.xy+params.extent.zw,0.5f,float2(size)-0.5f));
    float2 v=pose_delta[q].xy*params.extent.xy*params.lens.z;
    v*=min(1.0f,32.0f/max(0.001f,length(v)));
    final_out[p]=lens(int2(p),params,scene_map,depth_map,glow_map,v);
}
[numthreads(8,8,1)]
void restore_coverage(uint2 p:SV_DispatchThreadID){
    if(any(p>=uint2(params.extent.xy)))return;
    float a=normal_map[p].a;
    hdr_out[p]=a>0.0f?float4(scene_map[p].rgb,a):float4(0,0,0,0);
}
[numthreads(8,8,1)]
void illuminate(uint2 p:SV_DispatchThreadID){
    if(any(p>=uint2(params.extent.xy)))return;
    hdr_out[p]=scatter(int2(p),params,scene_map,depth_map,normal_map,sky_map,shadow_map,waves_map,mirror_map,cloud_map,ray_map,glow_map);
}
[numthreads(8,8,1)]
void bright_rows(uint2 p:SV_DispatchThreadID){
    if(any(p>=uint2(params.extent.xy)))return;
    hdr_out[p]=highlight(int2(p),params,scene_map);
}
[numthreads(8,8,1)]
void expose(uint2 p:SV_DispatchThreadID){
    if(any(p>=uint2(params.extent.xy)))return;
    final_out[p]=lens(int2(p),params,scene_map,depth_map,glow_map,float2(0,0));
}
[numthreads(8,8,1)]
void expose_motion(uint2 p:SV_DispatchThreadID){
    if(any(p>=uint2(params.extent.xy)))return;
    final_out[p]=lens(int2(p),params,scene_map,depth_map,glow_map,velocity(int2(p),params,depth_map,id_map,transforms,pose_delta));
}
