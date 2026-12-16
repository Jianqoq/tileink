ByteAddressBuffer config:register(t0);
ByteAddressBuffer objects:register(t1);
ByteAddressBuffer assignment:register(t2);
Texture2D<float4> visibility:register(t3);
Texture2D<float4> source:register(t4);
#ifdef __spirv__
[[vk::image_format("rgba32f")]]
#endif
RWTexture2D<float4> display:register(u5);
float3 palette(uint i){
    uint x=(i+1)*0x9e3779b9u;
    x=(x^(x>>16))*0x7feb352du;
    return 0.2+0.8*float3(x&255,(x>>8)&255,(x>>16)&255)/255;
}
[numthreads(8,8,1)]
void inspect(uint2 p:SV_DispatchThreadID){
    uint2 size;display.GetDimensions(size.x,size.y);
    if(any(p>=size))return;
    uint2 dy=uint2(0,size.y);
    float4 world=visibility.Load(int3(p+3*dy,0));
    if(world.w<=0){display[p]=float4(0.025,0.035,0.05,1);return;}
    uint mode=config.Load(0);
    float4 n=visibility.Load(int3(p,0)),id=visibility.Load(int3(p+dy,0));
    uint obj=uint(id.x);
    bool core=config.Load(8)!=0;
    float3 c=0;
    if(mode==0)c=palette(obj);
    else if(mode==1)c=palette(uint(id.y));
    else if(mode==2)c=palette(uint(asfloat(objects.Load(16+80*obj))));
    else if(mode==3)c=palette(config.Load(4)!=0?assignment.Load(4*obj):0);
    else if(mode==4)c=n.w/(1+n.w);
    else if(mode==5)c=0.5+0.5*n.xyz;
    else if(mode==6)c=float3(1-id.z-id.w,id.zw);
    else if(mode==7){
        float2 v=visibility.Load(int3(p+2*dy,0)).xy;
        c=abs(v.x)>1e7?float3(1,0,1):float3(0.5+v/32,length(v)/16);
    }else if(mode==8)c=frac(world.xyz);
    else if(mode==9||mode==10)c=0.5+0.5*read_attr(source,p,mode-9,size).xyz;
    else if(mode==11)c=read_attr(source,p,2,size).xyz;
    else if(mode==12)c=float3(frac(read_attr(source,p,3,size).xy),0);
    else if(mode==13)c=abs(read_attr(source,p,5,size).xyz);
    else if(mode==14)c=source.Load(int3(p,0)).rgb;
    else if(mode==15||mode==16)c=source.Load(int3(p+uint2(1,0)*size,0))[mode-15];
    else if(mode==17)c=0.5+0.5*source.Load(int3(p+(core?1:3)*dy,0)).xyz;
    else if(mode==18)c=palette(uint(source.Load(int3(p+(core?uint2(1,1):uint2(2,3))*size,0)).x));
    else c=core?0:source.Load(int3(p+2*dy,0)).z;
    display[p]=float4(saturate(c),1);
}
