void surface(uint2 p){
    uint2 size=settings.region.xy;
    float4 result[9];
    [unroll] for(uint k=0;k<9;k++)result[k]=0;
    if(visibility.Load(int3(p+uint2(0,3*size.y),0)).w>0){
        float4 id=visibility.Load(int3(p+uint2(0,size.y),0));
        float3 g=visibility.Load(int3(p,0)).xyz;
        ti_attributes(id,g,p,0,0,result);
    }
#ifdef PACKED
    dst[p]=asfloat(uint4(pack_unit(result[0]),pack_unit(result[1]),pack_pairs(result[2])));
    [unroll] for(uint k=1;k<4;k++)dst[p+uint2(k%2,k/2)*size]=asfloat(uint4(pack_pairs(result[1+2*k]),pack_pairs(result[2+2*k])));
#else
    [unroll] for(uint k=0;k<9;k++)dst[p+uint2(k%3,k/3)*size]=result[k];
#endif
}
