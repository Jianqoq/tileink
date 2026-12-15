// Current-to-previous unjittered UVs. The NGX bridge converts to input pixels.
#define MOTION_TABLE ByteAddressBuffer
#define COL(t,i,k) asfloat(t.Load4((i)*80+(k)*16))
#define SLOT_WORD(t,i) t.Load((i)*80+64)
/* MOTION */
#define IMAGE Texture2D<float4>
#define MIX lerp
#define FETCH(img,p) img.Load(int3(p,0))
/* WAVES */
struct Setup {
    float4 extent;float4x4 background;float4 flags;
    float4 sea,eye;
    float4x4 inverse_camera,camera,previous;
};
IMAGE waves:register(t7);
ConstantBuffer<Setup> params:register(b0);
Texture2D<float4> depth_map:register(t1);
Texture2D<float4> ids:register(t2);
ByteAddressBuffer transforms:register(t3);
Texture2D<float4> pose:register(t4);
#ifdef __spirv__
[[vk::image_format("rgba16f")]]
#endif
RWTexture2D<float4> motion_out:register(u5);
#ifdef __spirv__
[[vk::image_format("rgba16f")]]
#endif
RWTexture2D<float4> depth_out:register(u6);
[numthreads(8,8,1)]
void prepare_dlss(uint2 p:SV_DispatchThreadID){
    float2 size=params.extent.xy;
    if(any(p>=uint2(size)))return;
    float4 z=depth_map[p];
    float depth=z.a>0.0f?decode_depth(z):1.0f;
    float2 here=float2(p)+0.5f-params.extent.zw;
    float2 uv=here/size;
    // BLEND stores a reactive red marker, even over valid opaque depth.
    // Decode only covered IDs. Slot zero is the camera-only fallback.
    float4 key=ids[p];
    uint slot=key.a>0.0f ? object_slot(key) : 0u;
    float4 h=mul(params.background,float4(uv*float2(2,-2)+float2(-1,1),depth,1));
    if(slot!=0 && z.a>0.0f && PREVIOUS_SLOT(transforms,slot)!=0){
        float4 delta=params.flags.x>0.0f?pose[p]:float4(0,0,0,0);
        h=previous_clip(here,size,depth,params.extent.zw,delta,transforms,slot);
    }
    if(params.sea.w>0.0f && params.eye.y>params.sea.x){
        float2 ndc=(float2(p)+0.5f)/size*float2(2,-2)+float2(-1,1);
        float4 end=mul(params.inverse_camera,float4(ndc,depth,1));
        float3 view_delta=end.xyz-params.eye.xyz*end.w;
        float3 ray=normalize(view_delta);
        if(ray.y<0.0f){
            float opaque=z.a>0.0f?length(view_delta)/max(end.w,1.e-9f):1.e12f;
            float3 hit=wave_crossing(waves,params.sea,params.eye.xyz,ray,size.y,opaque);
            if(hit.x>0.0f){
                float3 pos=params.eye.xyz+ray*hit.x;
                float4 clip_now=mul(params.camera,float4(pos,1));
                depth=clip_now.z/clip_now.w;
                if(params.sea.w>1.0f)pos=previous_water(waves,pos,hit.y,hit.z,params.sea.x);
                h=mul(params.previous,float4(pos,1));
            }
        }
    }
    float2 v=h.w>0.0f?h.xy/h.w*float2(0.5f,-0.5f)+0.5f-uv:float2(0,0);
    motion_out[p]=float4(clamp(v,-2.0f,2.0f),0,0);
    depth_out[p]=float4(saturate(1.0f-depth),0,0,0);
}
