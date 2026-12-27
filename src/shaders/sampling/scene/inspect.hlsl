// Exports are always linear, even when the preview uses a false color.
Texture2D<float4> raw:register(t0);
#if VIEW_Motion || VIEW_ReflectionMotion
Texture2D<float2> source:register(t1);
#elif VIEW_Depth
Texture2D<float> source:register(t1);
#else
Texture2D<float4> source:register(t1);
#endif
#ifdef __spirv__
[[vk::image_format("rgba32f")]]
#endif
RWTexture2D<float4> result:register(u2);
#if DATA_PREVIEW
#ifdef __spirv__
[[vk::image_format("rgba8")]]
#endif
RWTexture2D<float4> preview:register(u3);
#endif
[numthreads(8,8,1)]
void main(uint2 dst:SV_DispatchThreadID){
    uint w,h;
    raw.GetDimensions(w,h);
    uint2 outputSize;
    result.GetDimensions(outputSize.x,outputSize.y);
    if(any(dst>=outputSize))return;
    uint2 p=min(uint2((float2(dst)+0.5)*float2(w,h)/outputSize),uint2(w-1,h-1));
    float3 c,display;
#if VIEW_Direct || VIEW_Indirect || VIEW_Emission || VIEW_Diffuse || VIEW_Reflection || VIEW_Transmission
    uint width,height;source.GetDimensions(width,height);
    uint n=width/w;
    uint first=n==2u?0u:5u;
    float3 layers[4];
    [unroll]for(uint i=0;i<4;i++){
        uint j=first+i;
        layers[i]=source[p+uint2(w*(j%n),h*(j/n))].rgb;
    }
#if VIEW_Direct
    c=layers[1];
#elif VIEW_Indirect
    c=max(0,raw[p].rgb-layers[0]-layers[1]);
#elif VIEW_Emission
    c=layers[0];
#elif VIEW_Diffuse
    c=max(0,raw[p].rgb-layers[0]-layers[2]-layers[3]);
#elif VIEW_Reflection
    c=layers[2];
#else
    c=layers[3];
#endif
#elif VIEW_Normal
    c=source[p].xyz;
    display=c*0.5+0.5;
#elif VIEW_Roughness
    c=display=source[p].www;
#elif VIEW_Depth
    c=source[p].xxx;
    display=saturate(1+log2(max(c,1e-12))/18);
#elif VIEW_Motion || VIEW_ReflectionMotion
    c=float3(source[p],0);
    float2 motion=c.xy*float2(w,h);
    display=float3(0.5+0.5*motion/(1+abs(motion)),saturate(length(motion)/8));
#elif VIEW_RrFiltered
    c=source[dst].rgb;
#else
    c=source[p].rgb;
    display=pow(saturate(c),1.0/2.2);
#endif
    result[dst]=float4(c,raw[p].w);
#if DATA_PREVIEW
    preview[dst]=float4(saturate(display),1);
#endif
}
