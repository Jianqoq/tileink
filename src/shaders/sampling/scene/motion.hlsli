float4 prior(uint i){
    uint w,h;prior_pose.GetDimensions(w,h);
    return prior_pose.Load(int3(i%w,i/w,0));
}
void motion(uint2 p){
    uint2 dy=uint2(0,settings.region.y);
    if(dst[p+3*dy].w==0)return;
    float4 hit=dst[p+dy];
    uint obj=uint(hit.x),prim=uint(hit.y);
    float4 info=asfloat(objects.Load4(16+80*obj));
    uint slot=uint(info.x);
    uint3 ids=mesh_buffers[NonUniformResourceIndex(3*slot+1)].Load3(12*prim);
    float3 weights=float3(1-hit.z-hit.w,hit.zw);
    uint2 pieces=uint2(prior(uint(asfloat(objects.Load(0)))*3+slot).xy);
    uint offset=pieces.x+(pieces.y<<16);
    float3 x=0;
    [unroll] for(uint k=0;k<3;k++){
        float3 vertex;
        if(info.w<0)vertex=prior(offset+ids[k]).xyz;
        else vertex=asfloat(mesh_buffers[NonUniformResourceIndex(3*slot)].Load3(uint(info.w)*ids[k]));
        x+=vertex*weights[k];
    }
    float3x4 model=float3x4(prior(3*obj),prior(3*obj+1),prior(3*obj+2));
    float4x4 vp=float4x4(asfloat(TI_RAW(4)),asfloat(TI_RAW(5)),asfloat(TI_RAW(6)),asfloat(TI_RAW(7)));
    // Cancel the previous camera and object translations before adding
    // the local offset. This preserves subpixel motion far from the origin.
    precise float4 clip=mul(vp,float4(model._m03_m13_m23,1))+mul(vp,float4(mul((float3x3)model,x),0));
    float2 velocity=float2(1e8f,1e8f);
    if(clip.w>0 && clip.z>=0 && clip.z<=clip.w)
        velocity=(clip.xy/clip.w*float2(0.5f,-0.5f)+0.5f)*settings.region.xy-(float2(p)+0.5f);
    dst[p+2*dy]=velocity.xyxy;
}
