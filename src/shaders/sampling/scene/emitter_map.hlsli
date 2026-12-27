// Use the material's UV set, wrap, transform, filtering and RGB decoding.
// A point on an emitter has no camera-space texture differentials.
#if (TI_BUILD_MAPS || TI_INTEGRATE) && defined(TI_PATH_IMAGES) && !TI_BASE_MAP_ONLY
float3 ti_emissive_map(uint row,uint obj,uint prim,float2 bary){
    float4 info=ti_table(objects,1u+obj*5u);
    uint slot=uint(info.x)*3u;
    uint stride=uint(abs(info.w))&255u;
    uint3 ids=mesh_buffers[NonUniformResourceIndex(slot+1u)].Load3(12u*prim);
    float3 w=float3(1-bary.x-bary.y,bary);
    Varying v=(Varying)0;
    [unroll]for(uint i=0;i<3;++i){
        uint a=stride*ids[i];
        v.uv01.xy+=w[i]*asfloat(mesh_buffers[NonUniformResourceIndex(slot)].Load2(a+24u));
        if(stride>32u){
            v.uv01.zw+=w[i]*asfloat(mesh_buffers[NonUniformResourceIndex(slot)].Load2(a+64u));
            v.uv23+=w[i]*asfloat(mesh_buffers[NonUniformResourceIndex(slot)].Load4(a+72u));
        }
    }
#if TI_POINT_COLOR || TI_POINT_EMISSION
    // The palette proof covers the complete page, UV0 and a level-zero
    // nearest lookup for both base and emission. Use the very same texel.
    uint width,height;
    path_maps[0].GetDimensions(width,height);
    uint2 texel=uint2(clamp(int2(floor(v.uv01.xy*float2(width,height))),0,int2(width,height)-1));
    float3 color=decode_srgb(path_maps[0].Load(int3(texel,0)).rgb);
#if TI_POINT_EMISSION
    return ti_program_emission(row,texel,width,v.uv01.xy*float2(width,height),color);
#else
    return color;
#endif
#else
    return mapped(0,0,0,v,row,4,true).rgb;
#endif
}
#endif
float3 ti_emitter_modulation(float4 source,float2 bary){
#if TI_INTEGRATE && defined(TI_PATH_IMAGES) && !TI_BASE_MAP_ONLY
    if(source.w>0)return ti_emissive_map(uint(source.w)-1u,uint(source.y),uint(source.z),bary);
#endif
    return 1;
}
