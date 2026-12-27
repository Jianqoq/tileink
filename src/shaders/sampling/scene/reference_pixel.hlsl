// Point readback. One invocation and eleven float4s, independent of film size.
// No presentation transform, filtering or offsets from the UI.
cbuffer Pick:register(b0){uint2 globalPixel;uint2 localPixel;};
Texture2D<float4> meanFilm:register(t1);
Texture2D<float4> transport:register(t2);
Texture2D<float4> beauty:register(t3);
#ifdef __spirv__
[[vk::image_format("rgba32f")]]
#endif
RWTexture2D<float4> recordOut:register(u4);
#ifdef HAS_RR
Texture2D<float2> motion:register(t5);
Texture2D<float4> normal:register(t6);
Texture2D<float> depth:register(t7);
Texture2D<float4> diffuse:register(t8);
Texture2D<float4> specular:register(t9);
Texture2D<float4> rrColor:register(t10);
Texture2D<float2> reflectedMotion:register(t11);
Texture2D<float4> rrFiltered:register(t12);
#endif

[numthreads(1,1,1)]
void main(){
    uint2 film, renderSize;
    beauty.GetDimensions(film.x,film.y);
    transport.GetDimensions(renderSize.x,renderSize.y);
    uint2 src=min(uint2((float2(globalPixel)+0.5)*renderSize/film),renderSize-1);
    recordOut[uint2(0,0)]=meanFilm[localPixel];
    recordOut[uint2(1,0)]=transport[src];
    recordOut[uint2(2,0)]=beauty[globalPixel];
#ifdef HAS_RR
    recordOut[uint2(3,0)]=float4(motion[src],0,0);
    recordOut[uint2(4,0)]=normal[src];
    recordOut[uint2(5,0)]=float4(depth[src],0,0,0);
    recordOut[uint2(6,0)]=diffuse[src];
    recordOut[uint2(7,0)]=specular[src];
    recordOut[uint2(8,0)]=rrColor[src];
    recordOut[uint2(9,0)]=float4(reflectedMotion[src],0,0);
    recordOut[uint2(10,0)]=rrFiltered[globalPixel];
#endif
}
