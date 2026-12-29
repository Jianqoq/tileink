// Per-pixel first-event decomposition. The owner may change between the
// producer and the continuation. A pixel never has two writers at once.
// Tiles 0..4 are transient, 5..8 contain the four independent totals.
// One-sample paths can overwrite the scratch after the last read.
uint2 ti_layer_pixel(uint2 p,uint i){
    uint columns=settings.features.z==1u?2u:3u;
    return p+settings.region.xy*uint2(i%columns,i/columns);
}
void ti_layer_begin(uint2 p){
    // A primary miss is visible background. Until a second scattering
    // event is reached all remaining energy is direct (including MIS).
    [unroll]for(uint i=0;i<5u;++i)path_layers[ti_layer_pixel(p,i)]=0;
}
void ti_layer_vertex(uint2 p,uint bounce,float3 sum){
    if(bounce<=1u)path_layers[ti_layer_pixel(p,bounce)]=float4(sum,1);
}
void ti_layer_light(uint2 p,float3 value,float3 diffuse,bool through){
    path_layers[ti_layer_pixel(p,2)]=float4(through?value:max(0,value-diffuse),through?1:0);
}
void ti_layer_scatter(uint2 p,float3 sum,float3 diffuse,bool through){
    path_layers[ti_layer_pixel(p,3)]=float4(sum,through?1:0);
    path_layers[ti_layer_pixel(p,4)]=float4(1-saturate(diffuse),1);
}
void ti_layer_resolve(uint2 p,float3 radiance,out float3 data[4]){
    float4 e=path_layers[p];
    float4 d=path_layers[ti_layer_pixel(p,1)];
    float4 lit=path_layers[ti_layer_pixel(p,2)];
    float4 prefix=path_layers[ti_layer_pixel(p,3)];
    float4 spec=path_layers[ti_layer_pixel(p,4)];
    float3 emitted=e.w==0?radiance:e.rgb;
    float3 direct=max(0,(d.w==0?radiance:d.rgb)-emitted);
    float3 tail=spec.w==0?0:max(0,radiance-prefix.rgb);
    float3 reflected=(lit.w==0?lit.rgb:0)+(prefix.w==0?tail*spec.rgb:0);
    float3 transmitted=(lit.w==0?0:lit.rgb)+(prefix.w==0?0:tail);
    data[0]=emitted;
    data[1]=direct;
    data[2]=reflected;
    data[3]=transmitted;
}
void ti_layer_end(uint2 p,uint sampleIndex,float4 result,TiSignals g){
#if TI_DISPERSION
    // The last band to trace need not hit the same surface as its siblings.
    // Use the contributions resolved inside the walk before reusing scratch.
    float3 data[4]=g.separated;
#else
    float3 data[4];
    ti_layer_resolve(p,result.rgb,data);
#endif
    [unroll]for(uint i=0;i<4u;++i){
        uint2 q=ti_layer_pixel(p,(settings.features.z==1u?0u:5u)+i);
        float4 value=result.w>0?float4(data[i],1):0;
        if(sampleIndex!=0u)value+=path_layers[q];
        if(sampleIndex+1u==settings.features.z)value/=float(settings.features.z);
        path_layers[q]=value;
    }
}
